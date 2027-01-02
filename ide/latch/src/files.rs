use super::*;
use anyhow::{Context as _, Result, ensure};
use std::io::Write;

impl Document {
    pub(super) fn store(&mut self, root: &Path, text: &str) -> Result<()> {
        ensure!(!root.as_os_str().is_empty(), "No local RTL folder");
        if self.new_file {
            project::create(root, &self.path, text)?;
            self.new_file = false;
        } else {
            if self.path.starts_with(root) {
                ensure!(
                    self.path.canonicalize()? == self.path,
                    "RTL file path changed"
                );
            }
            project::save(&self.path, &self.saved, text)?;
        }
        Ok(())
    }
}

impl Latch {
    pub(super) fn doc(
        &self,
        path: PathBuf,
        saved: String,
        breaks: Vec<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Document {
        let lines = sim::module_lines(&saved);
        let modules = lines.iter().map(|a| a.0.clone()).collect();
        let editor = cx.new(|c| Editor::new(saved.clone(), w, c));
        cx.subscribe_in(&editor, w, |s, id, event, w, c| {
            let Some(i) = s.docs.iter().position(|d| &d.editor == id) else {
                return;
            };
            match event {
                EditorEvent::Changed => {
                    let doc = &mut s.docs[i];
                    let text = doc.editor.read(c).text(c);
                    if s.memory_only {
                        doc.saved.clone_from(&text);
                    }
                    doc.dirty = doc.new_file || text != doc.saved;
                    doc.lines = sim::module_lines(&text);
                    doc.modules = doc.lines.iter().map(|a| a.0.clone()).collect();
                    s.revision += 1;
                    s.stale = true;
                    s.pause();
                    s.paused_at = None;
                    s.diagnostics.clear();
                    id.update(c, |e, c| {
                        e.set_diagnostics(vec![], c);
                        e.set_hint(None, c);
                        e.set_debug(None, s.docs[i].breaks.clone(), c);
                    });
                    if !s.memory_only {
                        w.set_window_edited(s.dirty());
                    }
                    s.source_changed(w, c);
                }
                EditorEvent::ToggleBreakpoint(n) => s.breakpoint(i, *n, c),
                EditorEvent::CursorMoved => {}
                EditorEvent::History(redo) => {
                    if s.sharing {
                        c.emit(SharedHistory(*redo));
                    } else {
                        id.update(c, |e, c| e.local_history(*redo, c));
                    }
                }
                EditorEvent::Definition(file, line, column) => s.navigate(
                    if *file == usize::MAX { i } else { *file },
                    *line,
                    *column,
                    w,
                    c,
                ),
            }
            c.notify()
        })
        .detach();
        Document {
            path,
            saved,
            new_file: false,
            dirty: false,
            editor,
            modules,
            lines,
            breaks,
        }
    }
    pub fn breakpoint(&mut self, i: usize, n: usize, c: &mut Context<Self>) {
        let Some(doc) = self.docs.get_mut(i) else {
            return;
        };
        let b = &mut doc.breaks;
        if b.contains(&n) {
            b.retain(|k| *k != n)
        } else {
            b.push(n);
            b.sort_unstable()
        }
        self.sync_editor(c);
        c.notify()
    }
    fn location(&self, c: &App) -> Option<(usize, usize, usize)> {
        let d = self.docs.get(self.active)?;
        let (l, k) = d.editor.read(c).position(c);
        Some((self.active, l, k))
    }
    fn go(&mut self, where_to: (usize, usize, usize), w: &mut Window, c: &mut Context<Self>) {
        let (i, line, column) = where_to;
        if i >= self.docs.len() {
            return;
        }
        self.activate(i, None, w, c);
        self.docs[i]
            .editor
            .update(c, |e, c| e.goto_position(line, column, w, c));
    }
    pub fn navigate(
        &mut self,
        i: usize,
        line: usize,
        column: usize,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        if let Some(cur) = self.location(c)
            && cur != (i, line, column)
        {
            if self.back_stack.len() >= 128 {
                self.back_stack.remove(0);
            }
            self.back_stack.push(cur);
            self.forward_stack.clear();
        }
        self.go((i, line, column), w, c)
    }
    pub fn history(&mut self, forward: bool, w: &mut Window, c: &mut Context<Self>) {
        let next = if forward {
            self.forward_stack.pop()
        } else {
            self.back_stack.pop()
        };
        if let Some(next) = next {
            if let Some(cur) = self.location(c) {
                if forward {
                    self.back_stack.push(cur)
                } else {
                    self.forward_stack.push(cur)
                }
            }
            self.go(next, w, c);
        }
    }
    pub fn activate(
        &mut self,
        i: usize,
        line: Option<usize>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) {
        if i >= self.docs.len() {
            return;
        }
        self.active = i;
        if !self.tabs.contains(&i) {
            self.tabs.push(i)
        }
        self.sync_symbols(i, c);
        self.sync_editor(c);
        if let Some(line) = line {
            self.docs[i].editor.update(c, |e, c| e.goto(line, w, c))
        }
        self.focus(w, c);
        c.notify()
    }
    pub(super) fn sync_symbols(&self, i: usize, c: &mut Context<Self>) {
        let symbols = self
            .docs
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(j, d)| (j, label(&d.path), d.editor.read(c).symbols()))
            .collect();
        self.docs[i]
            .editor
            .update(c, |e, c| e.set_project_symbols(symbols, c));
    }

    /// Enroll newly discovered sources in the current design without opening
    /// tabs, moving focus or replacing live buffers. Existing document indices
    /// must stay valid for editor navigation, breakpoints and diagnostics.
    pub fn add_workspace_sources(
        &mut self,
        files: &std::collections::BTreeSet<String>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<usize> {
        ensure!(!self.memory_only, "This workspace has no local RTL folder");
        let loaded: HashSet<_> = self.docs.iter().map(|d| d.path.as_path()).collect();
        let paths: Vec<_> = files
            .iter()
            .map(|name| self.root.join(name))
            .filter(|path| !loaded.contains(path.as_path()))
            .collect();
        let added = paths.len();
        if added == 0 {
            return Ok(0);
        }
        ensure!(
            self.docs.len() + added <= 300,
            "RTL projects support up to 300 files"
        );
        let mut additions = Vec::with_capacity(added);
        for path in paths {
            ensure!(
                path.starts_with(&self.root)
                    && path.canonicalize()? == path
                    && path.is_file()
                    && project::allowed(&path),
                "Cannot add RTL file {}",
                path.display()
            );
            let saved = project::load(&path)?;
            additions.push(self.doc(path, saved, vec![], w, c));
        }
        self.docs.extend(additions);
        if self.top.is_empty() {
            let modules = self.docs.iter().flat_map(|doc| &doc.modules);
            self.top = modules
                .clone()
                .find(|m| *m == "top")
                .or_else(|| modules.into_iter().next())
                .cloned()
                .unwrap_or_default();
        }
        self.sync_symbols(self.active, c);
        self.pristine = false;
        self.stale = true;
        self.revision += 1;
        self.pause();
        self.source_changed(w, c);
        c.notify();
        Ok(added)
    }
    pub fn open(
        &mut self,
        path: PathBuf,
        session: Option<&Session>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.memory_only && !self.sharing,
            "Open a separate RTL project outside the shared session"
        );
        let path = path.canonicalize()?;
        let paths = project::collect(&path)?;
        let pristine = project::pristine(&path, &paths);
        let restore = session.filter(|r| r.path == path);
        let mut docs = vec![];
        for p in &paths {
            let saved = project::load(p)?;
            let breaks = restore
                .and_then(|r| r.breaks.get(p))
                .cloned()
                .unwrap_or_default();
            docs.push(self.doc(p.clone(), saved, breaks, w, c));
        }
        self.cancel_flash(c);
        self.pause();
        self.docs = docs;
        self.source = path.clone();
        self.root = if path.is_file() {
            path.parent().unwrap().to_owned()
        } else {
            path.clone()
        };
        self.pristine = pristine;
        self.revision += 1;
        self.stale = true;
        self.job += 1;
        self.busy = false;
        self.imported = false;
        self.watched = None;
        self.board = None;
        self.collapsed.clear();
        self.resume_drive = false;
        self.back_stack.clear();
        self.forward_stack.clear();
        self.tests = testing::Suite::default();
        self.tests.selected = restore.and_then(|r| r.bench.clone());
        self.last_error = None;
        self.failed = false;
        self.log.clear();
        self.diagnostics.clear();
        self.trace = Arc::default();
        self.scopes.clear();
        self.waves
            .update(c, |v, c| v.set_trace(self.trace.clone(), 0, c));
        self.cycles = restore
            .map(|r| r.cycles)
            .filter(|n| (1..=10000).contains(n))
            .unwrap_or(20);
        self.discover(c);
        if self
            .tests
            .selected
            .as_ref()
            .is_some_and(|bench| !self.docs.iter().any(|d| d.modules.contains(bench)))
        {
            self.tests.selected = None;
        }
        let preferred = if pristine { "counter" } else { "top" };
        let target = restore.map(|r| r.top.as_str()).unwrap_or(preferred);
        self.top = self
            .docs
            .iter()
            .flat_map(|d| &d.modules)
            .find(|m| *m == target)
            .or_else(|| {
                self.docs
                    .iter()
                    .flat_map(|d| &d.modules)
                    .find(|m| !self.tests.benches.iter().any(|b| b.top == **m))
            })
            .or_else(|| self.docs.iter().flat_map(|d| &d.modules).next())
            .cloned()
            .unwrap_or_default();
        self.active = restore
            .and_then(|r| paths.iter().position(|p| p == &r.file))
            .or_else(|| self.docs.iter().position(|d| d.modules.contains(&self.top)))
            .unwrap_or(0);
        self.tabs = if self.docs.is_empty() {
            vec![]
        } else {
            vec![self.active]
        };
        if pristine {
            self.tabs.extend(
                (0..paths.len()).filter(|&i| i != self.active && project::is_source(&paths[i])),
            )
        }
        self.inspect = false;
        self.tab = DockTab::Waves;
        self.memory = memory::Panel::default();
        self.zoomed = false;
        self.playing = false;
        self.now = 0;
        self.paused_at = None;
        self.drives.clear();
        if self.pristine && self.top == "counter" {
            self.now = 95;
        }
        self.search.update(c, |q, c| q.set_value("", w, c));
        w.set_window_edited(false);
        self.open_hardware(w, c);
        self.activate(self.active, None, w, c);
        if pristine && !self.sharing {
            self.build(false, false, w, c)
        }
        c.notify();
        Ok(())
    }
    pub fn save_all(&mut self, w: &mut Window, c: &mut Context<Self>) -> Result<()> {
        for i in 0..self.docs.len() {
            self.save_one(i, w, c)?
        }
        Ok(())
    }
    pub fn save_one(&mut self, i: usize, w: &mut Window, c: &mut Context<Self>) -> Result<()> {
        if let Some(d) = self.docs.get_mut(i).filter(|d| d.dirty) {
            let text = d.editor.read(c).text(c);
            d.store(&self.root, &text)
                .with_context(|| format!("Cannot save {}", d.path.display()))?;
            d.saved = text;
            d.dirty = false;
            w.set_window_edited(self.docs.iter().any(|d| d.dirty));
            c.notify()
        }
        Ok(())
    }
    pub fn leave(&mut self, op: Op, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only || self.sharing {
            return self.error(
                "Leave the shared workspace to open another design.".into(),
                c,
            );
        }
        self.pause();
        if self.docs.iter().any(|d| d.dirty) {
            let prompt = w.prompt(
                PromptLevel::Warning,
                "Save changes to this project?",
                Some("Unsaved edits will be lost if you discard them."),
                &[
                    PromptButton::ok("Save All"),
                    PromptButton::cancel("Cancel"),
                    PromptButton::new("Discard Changes"),
                ],
                c,
            );
            c.spawn_in(w, async move |view, c| {
                let answer = prompt.await.ok();
                let _ = view.update_in(c, |s, w, c| {
                    if answer == Some(0) {
                        if let Err(e) = s.save_all(w, c) {
                            s.error(format!("{e:#}"), c);
                            return;
                        }
                    } else if answer != Some(2) {
                        return;
                    }
                    s.finish_leave(op, w, c)
                });
            })
            .detach()
        } else {
            self.finish_leave(op, w, c)
        }
    }
    fn finish_leave(&mut self, op: Op, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only || self.sharing {
            return;
        }
        let probe = matches!(op, Op::Probe);
        let path = match op {
            Op::Example => project::example(),
            Op::Probe => project::uart_probe(),
            Op::Load(p) => Ok(p),
            _ => return,
        };
        if let Err(e) = path.and_then(|p| self.open(p, None, w, c)) {
            self.error(format!("{e:#}"), c)
        } else if probe {
            self.cycles = 6000;
            self.perform(Op::Hw(fpga::Action::Show), w, c);
        }
    }
    pub fn pick(&mut self, op: Op, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only || self.sharing {
            return self.error(
                "Leave the shared workspace to open another design.".into(),
                c,
            );
        }
        let prompt = c.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: !matches!(op, Op::Import),
            multiple: false,
            prompt: Some("Open".into()),
        });
        c.spawn_in(w, async move |view, c| {
            if let Ok(Ok(Some(mut paths))) = prompt.await
                && let Some(p) = paths.pop()
            {
                let _ = view.update_in(c, |s, w, c| {
                    if matches!(op, Op::Import) || p.extension().is_some_and(|x| x == "vcd") {
                        s.import(p, w, c)
                    } else {
                        s.leave(Op::Load(p), w, c)
                    }
                });
            }
        })
        .detach()
    }
    pub fn output(&mut self, op: Op, w: &mut Window, c: &mut Context<Self>) {
        let name = match op {
            Op::Export => format!("{}.vcd", self.trace.top),
            Op::NewProject => "logic_lab".into(),
            Op::NewBench => format!(
                "tb_{}.sv",
                if self.top.is_empty() {
                    "top"
                } else {
                    &self.top
                }
            ),
            Op::SaveAs => self
                .docs
                .get(self.active)
                .map(|d| label(&d.path))
                .unwrap_or("top.sv".into()),
            _ => "module.sv".into(),
        };
        if self.memory_only || self.sharing {
            if matches!(op, Op::NewFile | Op::NewBench) {
                c.emit(NewSource(name));
            } else {
                self.error("Use workspace actions to save a local copy.".into(), c);
            }
            return;
        }
        let dir = if matches!(op, Op::NewProject) {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Documents")
        } else {
            self.root.clone()
        };
        let prompt = c.prompt_for_new_path(&dir, Some(&name));
        c.spawn_in(w, async move |view, c| {
            if let Ok(Ok(Some(p))) = prompt.await {
                let _ = view.update_in(c, |s, w, c| {
                    if let Err(e) = s.write_output(op, p, w, c) {
                        s.error(format!("{e:#}"), c)
                    }
                });
            }
        })
        .detach()
    }
    pub(super) fn write_output(
        &mut self,
        op: Op,
        mut p: PathBuf,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.memory_only
                && (!self.sharing
                    || matches!(op, Op::NewFile | Op::NewBench) && p.starts_with(&self.root)),
            "Cannot write outside the shared workspace"
        );
        if matches!(op, Op::Export) {
            ensure!(!self.trace.vcd.is_empty(), "Build a simulation first.");
            if p.extension().is_none() {
                p.set_extension("vcd");
            }
            ensure!(
                p.extension().is_some_and(|e| e == "vcd"),
                "Choose a .vcd filename"
            );
            project::atomic(&p, &self.trace.vcd)?;
            c.reveal_path(&p);
            return Ok(());
        }
        if matches!(op, Op::NewProject) {
            fs::create_dir(&p).context("Choose a new directory name for the project")?;
            let file = p.join("top.sv");
            fs::File::create_new(&file)?.write_all(project::template(&file).as_bytes())?;
            self.leave(Op::Load(p), w, c);
            return Ok(());
        }
        if p.extension().is_none() {
            p.set_extension("sv");
        }
        ensure!(project::allowed(&p), "Use .v, .sv, .vh, .svh, .mem or .hex");
        if matches!(op, Op::SaveAs) {
            ensure!(
                self.docs.iter().all(|d| d.path != p),
                "This file is already open. Use Save instead."
            );
            let doc = self.docs.get(self.active).context("No open file")?;
            let text = doc.editor.read(c).text(c);
            project::atomic(&p, text.as_bytes())?;
            let d = &mut self.docs[self.active];
            d.path = p.clone();
            d.saved = text;
            d.new_file = false;
            d.dirty = false;
            if self.source.is_file() {
                self.source = p.clone();
                self.root = p.parent().unwrap().into()
            }
            w.set_window_edited(self.docs.iter().any(|d| d.dirty));
        } else {
            let text = if matches!(op, Op::NewBench) {
                ensure!(
                    project::is_source(&p),
                    "Choose a .v or .sv file for the testbench"
                );
                let template = project::bench_template(&p);
                let Some((name, _)) = sim::module_lines(&template).into_iter().next() else {
                    anyhow::bail!("Choose a valid testbench name")
                };
                ensure!(
                    !self.docs.iter().any(|d| d.modules.contains(&name)),
                    "This module name is already in use"
                );
                template
            } else {
                project::template(&p)
            };
            fs::File::create_new(&p)
                .with_context(|| format!("Cannot create {}", p.display()))?
                .write_all(text.as_bytes())?;
            let d = self.doc(p, text, vec![], w, c);
            self.docs.push(d);
            if self.source.is_file() && self.docs.iter().all(|d| d.path.starts_with(&self.root)) {
                self.source = self.root.clone();
            }
            if self.top.is_empty() {
                self.top = self
                    .docs
                    .last()
                    .unwrap()
                    .modules
                    .first()
                    .cloned()
                    .unwrap_or_default()
            }
            self.activate(self.docs.len() - 1, None, w, c)
        }
        self.stale = true;
        self.pristine = false;
        self.pause();
        self.revision += 1;
        self.source_changed(w, c);
        if matches!(op, Op::NewBench) {
            self.tests.selected = self.docs[self.active].modules.first().cloned();
            self.tests.detail.clear();
            self.show_tests(c);
            self.navigate(self.active, 5, 5, w, c);
        }
        c.notify();
        Ok(())
    }
}
