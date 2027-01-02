use super::*;

// Turn a timeline into the held switch positions for the next run.
// Sample only through the current playhead when the user rewinds early.
fn hold_inputs(drives: &mut Vec<Drive>, now: u64) -> bool {
    if drives.iter().all(|d| d.at_ns == 0) {
        return false;
    }
    let mut latest = BTreeMap::<String, (u64, u64)>::new();
    for d in drives.iter().filter(|d| d.at_ns <= now) {
        let entry = latest.entry(d.signal.clone()).or_default();
        if d.at_ns >= entry.0 {
            *entry = (d.at_ns, d.value)
        }
    }
    *drives = latest
        .into_iter()
        .map(|(signal, (_, value))| Drive {
            signal,
            at_ns: 0,
            value,
        })
        .collect();
    true
}

impl Latch {
    pub fn rewind(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.pause();
        self.wrap(false, w, c);
    }
    fn wrap(&mut self, start: bool, w: &mut Window, c: &mut Context<Self>) -> bool {
        let changed = !self.imported && hold_inputs(&mut self.drives, self.now);
        self.seek(0, c);
        if changed && !self.stale {
            self.build(false, start, w, c);
            return true;
        }
        false
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.play_id += 1
    }
    pub fn seek(&mut self, t: u64, c: &mut Context<Self>) {
        self.now = t.min(self.trace.duration_ns);
        self.paused_at = None;
        self.waves.update(c, |v, c| v.set_time(self.now, c));
        self.sync_editor(c);
        c.notify()
    }
    pub fn step(&mut self, forward: bool, c: &mut Context<Self>) {
        self.pause();
        self.seek(
            if forward {
                self.next()
            } else {
                self.trace
                    .edges
                    .iter()
                    .rev()
                    .find(|&&t| t < self.now)
                    .copied()
                    .unwrap_or(0)
            },
            c,
        )
    }
    fn next(&self) -> u64 {
        self.trace
            .edges
            .get(self.trace.edges.partition_point(|&t| t <= self.now))
            .copied()
            .unwrap_or(self.trace.duration_ns)
    }
    pub fn play(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.refresh_firmware(w, c);
        if self.playing {
            self.pause();
            c.notify();
            return;
        }
        if self.busy {
            return;
        }
        if self.stale || self.trace.signals.is_empty() {
            self.now = 0;
            self.build(false, true, w, c);
            return;
        }
        if self.trace.duration_ns == 0 {
            return;
        }
        if self.now >= self.trace.duration_ns && self.wrap(true, w, c) {
            return;
        }
        self.playing = true;
        self.paused_at = None;
        self.play_id += 1;
        let token = self.play_id;
        c.spawn_in(w, async move |view, c| {
            loop {
                c.background_executor()
                    .timer(Duration::from_millis(240))
                    .await;
                let again = view
                    .update_in(c, |s, w, c| {
                        if !s.playing || s.play_id != token {
                            return false;
                        }
                        if s.now >= s.trace.duration_ns {
                            if !s.looped {
                                s.pause();
                                c.notify();
                                return false;
                            }
                            return !s.wrap(true, w, c);
                        }
                        let next = s.next();
                        let mut hit = None;
                        if !s.imported {
                            for (i, doc) in s.docs.iter().enumerate() {
                                for &line in &doc.breaks {
                                    let times = s.trace.hits_at(&doc.path, line);
                                    if let Some(&t) =
                                        times.get(times.partition_point(|&t| t <= s.now))
                                        && t <= next
                                    {
                                        hit = Some(
                                            hit.map_or((t, i, line), |old: (u64, usize, usize)| {
                                                old.min((t, i, line))
                                            }),
                                        )
                                    }
                                }
                            }
                        }
                        if let Some((t, i, n)) = hit {
                            s.pause();
                            s.seek(t, c);
                            s.paused_at = Some((i, n));
                            s.activate(i, Some(n), w, c)
                        } else {
                            s.seek(next, c);
                            if next >= s.trace.duration_ns && !s.looped {
                                s.pause()
                            }
                        }
                        s.playing
                    })
                    .unwrap_or(false);
                if !again {
                    break;
                }
            }
        })
        .detach();
        c.notify()
    }
    pub fn sync_editor(&self, c: &mut Context<Self>) {
        let Some(doc) = self.docs.get(self.active) else {
            return;
        };
        let mut mark = None;
        if !self.stale && !self.imported {
            // Pick the deepest covered statement at the preceding edge.
            let upto = self.trace.edges.partition_point(|&t| t <= self.now);
            let t = if upto > 0 {
                self.trace.edges[upto - 1]
            } else {
                self.now
            };
            mark = self
                .trace
                .hits
                .iter()
                .filter_map(|((p, n), ts)| {
                    (p == &doc.path && ts.binary_search(&t).is_ok()).then_some(*n)
                })
                .max();
            if let Some((i, n)) = self.paused_at
                && i == self.active
            {
                mark = Some(n)
            }
        }
        let hint = mark
            .and_then(|n| doc.saved.lines().nth(n.checked_sub(1)?))
            .and_then(|line| {
                let lhs = line
                    .split_once("<=")
                    .or_else(|| line.split_once('='))?
                    .0
                    .split_whitespace()
                    .last()?;
                let sig = self
                    .trace
                    .signals
                    .iter()
                    .find(|s| s.name == lhs && s.width <= 64)?;
                let bits = sig.value_at(self.now);
                Some(format!("{lhs} = {}", u64::from_str_radix(bits, 2).ok()?))
            });
        doc.editor.update(c, |e, c| {
            e.set_signal(
                self.watched
                    .and_then(|i| self.trace.signals.get(i))
                    .map(|s| s.name.clone()),
                c,
            );
            e.set_hint(hint, c);
            e.set_debug(mark, doc.breaks.clone(), c);
        });
    }
    pub fn diagnose(&mut self, c: &mut Context<Self>) {
        self.diagnostics.clear();
        for row in self
            .log
            .lines()
            .filter(|l| l.starts_with("%Error") || l.starts_with("%Warning"))
        {
            for (i, d) in self.docs.iter().enumerate() {
                if let Some((_, rest)) = row.split_once(&format!("{}:", d.path.display())) {
                    if let Some((n, detail)) = rest.split_once(':')
                        && let Ok(n) = n.parse()
                    {
                        self.diagnostics.push((i, n, detail.trim().to_owned()))
                    }
                    break;
                }
            }
        }
        for (i, d) in self.docs.iter().enumerate() {
            let problems = self
                .diagnostics
                .iter()
                .filter(|a| a.0 == i)
                .map(|a| (a.1, a.2.clone()))
                .collect();
            d.editor.update(c, |e, c| e.set_diagnostics(problems, c));
        }
    }
    pub fn build(&mut self, lint: bool, start: bool, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only {
            return self.error(LOCAL_TOOLS.into(), c);
        }
        self.refresh_firmware(w, c);
        if self.busy {
            return;
        }
        self.pause();
        if let Err(e) = self.save_all(w, c) {
            return self.error(format!("{e:#}"), c);
        }
        if !self.docs.iter().any(|d| d.modules.contains(&self.top)) {
            self.top = self
                .docs
                .iter()
                .flat_map(|d| &d.modules)
                .next()
                .cloned()
                .unwrap_or_default()
        }
        if self.top.is_empty() {
            return self.error(
                "No top module found. Add a module to a .v or .sv file.".into(),
                c,
            );
        }
        if self.pristine {
            self.pristine = project::pristine(
                &self.root,
                &self.docs.iter().map(|d| d.path.clone()).collect::<Vec<_>>(),
            );
        }
        let mut drives = self.drives.clone();
        if self.pristine && self.top == "counter" {
            for (at_ns, value) in [(42, 0), (62, 1)] {
                if !self
                    .drives
                    .iter()
                    .any(|d| d.signal == "en" && d.at_ns <= at_ns)
                {
                    drives.push(Drive {
                        signal: "en".into(),
                        at_ns,
                        value,
                    })
                }
            }
        }
        let files = self.docs.iter().map(|d| d.path.clone()).collect();
        let root = self.root.clone();
        let req = sim::Request {
            root: Some(root.clone()),
            files,
            top: self.top.clone(),
            cycles: self.cycles,
            drives,
        };
        self.busy = true;
        self.failed = false;
        self.job += 1;
        let job = self.job;
        let revision = self.revision;
        self.last_error = None;
        self.log = format!(
            "Verilator   ·   {}   ·   {}…",
            self.top,
            if lint { "Linting" } else { "Building model" }
        );
        if lint {
            self.show_dock(c);
            self.tab = DockTab::Console
        }
        c.spawn_in(w, async move |view, c| {
            let res = c
                .background_executor()
                .spawn(async move {
                    if lint {
                        sim::lint(&req).map(|s| (None, s))
                    } else {
                        let image = rom::read(&root).map_err(|e| format!("Firmware: {e:#}"))?;
                        if image.is_some() && req.files.contains(&root.join(rom::HEX)) {
                            return Err(
                                "Rename the project's firmware.hex before using the Ember export"
                                    .into(),
                            );
                        }
                        sim::run_with_firmware(req, image).map(|t| {
                            let log = t.log.clone();
                            (Some(t), log)
                        })
                    }
                })
                .await;
            let _ = view.update_in(c, |s, w, c| {
                if s.job != job {
                    return;
                }
                s.busy = false;
                s.refresh_firmware(w, c);
                if s.revision != revision {
                    s.log =
                        "Source or settings changed during build. Build again to refresh.".into();
                    c.notify();
                    return;
                }
                match res {
                    Ok((t, log)) => {
                        s.log = log;
                        if let Some(t) = t {
                            s.accept(t, false, c);
                            if start {
                                s.play(w, c)
                            }
                        }
                    }
                    Err(e) => {
                        if !lint {
                            s.stale = true
                        }
                        s.error(e, c)
                    }
                }
                s.diagnose(c);
                c.notify()
            });
        })
        .detach();
        c.notify()
    }

    fn accept(&mut self, t: Trace, imported: bool, c: &mut Context<Self>) {
        let prev = if self.trace.top == t.top {
            self.board.and_then(|i| self.trace.signals.get(i))
        } else {
            None
        };
        self.board = prev
            .and_then(|sig| t.signals.iter().position(|v| v.path == sig.path))
            .or_else(|| {
                t.signals
                    .iter()
                    .position(|s| matches!(s.name.as_str(), "count" | "acc"))
            })
            .or_else(|| t.signals.iter().position(|s| s.width > 1))
            .or_else(|| {
                t.signals
                    .iter()
                    .position(|s| !t.inputs.iter().any(|p| p.name == s.name))
            })
            .or(Some(0));
        self.watched = None;
        self.imported = imported;
        self.stale = false;
        self.failed = false;
        if self.tab != DockTab::Memory
            && (imported || !matches!(self.tab, DockTab::Tests | DockTab::Hardware))
        {
            self.tab = DockTab::Waves;
        }
        self.last_error = None;
        let mut scopes = BTreeMap::<String, bool>::new();
        for sig in &t.signals {
            let mut path = sig.path.as_str();
            let mut has_children = false;
            while let Some((parent, _)) = path.rsplit_once('.') {
                if let Some(flag) = scopes.get_mut(parent) {
                    *flag |= has_children;
                    break;
                }
                scopes.insert(parent.to_owned(), has_children);
                has_children = true;
                path = parent;
            }
        }
        self.scopes = scopes.into_iter().collect();
        self.trace = Arc::new(t);
        self.now = self.now.min(self.trace.duration_ns);
        self.waves
            .update(c, |v, c| v.set_trace(self.trace.clone(), self.now, c));
        self.seek(self.now, c);
    }
    pub fn import(&mut self, p: PathBuf, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only || self.sharing {
            return self.error("Leave the shared workspace to import a trace.".into(), c);
        }
        self.pause();
        self.busy = true;
        self.job += 1;
        let job = self.job;
        c.spawn_in(w, async move |view, c| {
            let result = c
                .background_executor()
                .spawn(async move { sim::read_vcd(&p) })
                .await;
            let _ = view.update_in(c, |s, _, c| {
                if s.job != job {
                    return;
                }
                s.busy = false;
                match result {
                    Ok(t) => {
                        s.now = 0;
                        s.log = format!("Imported trace • {} signals\n{}", t.signals.len(), t.log);
                        s.accept(t, true, c);
                        s.show_dock(c);
                        s.inspect = true;
                        s.right = true;
                        s.zoomed = false
                    }
                    Err(e) => s.error(e, c),
                }
            });
        })
        .detach();
        c.notify()
    }
    pub fn drive(&mut self, signal: String, value: u64, w: &mut Window, c: &mut Context<Self>) {
        let resume = std::mem::take(&mut self.resume_drive) || self.playing;
        if self.busy || self.imported || self.stale {
            return;
        }
        if self.now >= self.trace.duration_ns {
            hold_inputs(&mut self.drives, self.now);
            self.now = 0;
        }
        self.drives
            .retain(|d| d.signal != signal || d.at_ns < self.now);
        self.drives.push(Drive {
            signal,
            at_ns: self.now,
            value,
        });
        self.build(false, resume, w, c)
    }
}

#[cfg(test)]
mod tests {
    use super::{Drive, hold_inputs};
    #[test]
    fn wrap_holds_last_value_without_replaying_future_changes() {
        let drive = |signal: &str, at_ns, value| Drive {
            signal: signal.into(),
            at_ns,
            value,
        };
        let mut drives = vec![
            drive("a", 0, 1),
            drive("b", 20, 2),
            drive("a", 10, 0),
            drive("a", 30, 1),
            drive("c", 35, 7),
        ];
        assert!(hold_inputs(&mut drives, 20));
        assert_eq!(
            drives
                .iter()
                .map(|d| (d.signal.as_str(), d.at_ns, d.value))
                .collect::<Vec<_>>(),
            [("a", 0, 0), ("b", 0, 2)]
        );
        assert!(!hold_inputs(&mut drives, 0));
    }
}
