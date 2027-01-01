//! Independent test runs use snapshots of the editor buffers. A completed
//! job can publish results only while the exact revision is still current.
use super::ui::{btn, col, dot, glyph, icon, mono, row, space};
use super::*;
use gpui_component::tooltip::Tooltip;
use sim::{Assertion, Bench, TestResult, Verdict};
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::TempDir;

type Buffers = Vec<(PathBuf, String)>;

#[derive(Default)]
pub(super) struct Suite {
    pub selected: Option<String>,
    pub benches: Vec<Bench>,
    pub detail: String,
    pub results: Vec<TestResult>,
    pub running: bool,
    pub auto: bool,
    waiting: bool,
    queued: Option<bool>,
    directory: Option<Arc<TempDir>>,
    paths: Vec<PathBuf>,
    error: Option<String>,
    cancelled: Arc<AtomicBool>,
    discovery: Option<u64>,
}

impl Drop for Suite {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn verdict(v: Verdict, t: Palette) -> (&'static str, Hsla) {
    match v {
        Verdict::Pass => ("Passed", t.green),
        Verdict::Fail => ("Failed", t.red),
        Verdict::Incomplete => ("Incomplete", t.amber),
        Verdict::Error => ("Error", t.red),
    }
}

impl Suite {
    pub(super) fn stop_auto(&mut self) {
        self.auto = false;
        self.waiting = false;
        self.queued = None;
    }
    fn chosen(&self, top: &str) -> Option<&str> {
        self.selected.as_deref().or_else(|| {
            self.benches
                .iter()
                .find(|b| b.top == top || b.targets.iter().any(|s| s == top))
                .or(self.benches.first())
                .map(|b| b.top.as_str())
        })
    }
    pub fn indicator(&self, t: Palette) -> Option<Hsla> {
        if self.error.is_some() {
            return Some(t.red);
        }
        if self.running || self.waiting {
            return Some(t.accent);
        }
        self.results
            .iter()
            .map(|r| r.verdict)
            .max_by_key(|v| match v {
                Verdict::Pass => 0,
                Verdict::Incomplete => 1,
                _ => 2,
            })
            .map(|v| verdict(v, t).1)
    }
    fn invalidate(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.queued = None;
        self.results.clear();
        self.error = None;
    }
}

fn execute(
    dir: &TempDir,
    root: &Path,
    buffers: Buffers,
    tops: Vec<String>,
    cycles: usize,
    cancelled: &AtomicBool,
) -> std::io::Result<Vec<TestResult>> {
    let (mapping, _) = project::stage_buffers(dir.path(), root, buffers)?;
    let mut results = vec![];
    for top in tops {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let mut r = sim::test(sim::Request {
            root: Some(dir.path().canonicalize()?),
            files: mapping.iter().map(|(p, _)| p.clone()).collect(),
            top,
            cycles,
            drives: vec![],
        });
        for (dst, original) in &mapping {
            for check in &mut r.assertions {
                if check.path == *dst {
                    check.path.clone_from(original);
                }
            }
            if r.log.contains(dst.to_string_lossy().as_ref()) {
                r.log = r.log.replace(
                    dst.to_string_lossy().as_ref(),
                    original.to_string_lossy().as_ref(),
                );
            }
        }
        results.push(r);
    }
    Ok(results)
}

impl Latch {
    pub(super) fn buffers(&self, c: &App) -> Buffers {
        self.docs
            .iter()
            .map(|d| (d.path.clone(), d.editor.read(c).text(c)))
            .collect()
    }
    pub fn discover(&mut self, c: &App) {
        if self.tests.discovery != Some(self.revision) {
            self.tests.benches = sim::benches(&self.buffers(c));
            self.tests.discovery = Some(self.revision);
        }
    }
    pub fn source_changed(&mut self, w: &mut Window, c: &mut Context<Self>) {
        self.hardware_changed(w, c);
        self.tests.invalidate();
        self.tests.waiting = self.tests.auto;
        let version = self.revision;
        c.spawn_in(w, async move |view, c| {
            c.background_executor()
                .timer(Duration::from_millis(950))
                .await;
            // Only parse an idle revision, off the UI thread. A newer edit
            // invalidates both the delayed discovery and its potential test run.
            let Ok(Some(files)) = view.read_with(c, |s, c| {
                (s.revision == version).then(|| {
                    s.docs
                        .iter()
                        .filter(|d| project::is_source(&d.path))
                        .map(|d| (d.path.clone(), d.editor.read(c).text(c)))
                        .collect::<Buffers>()
                })
            }) else {
                return;
            };
            let benches = c
                .background_executor()
                .spawn(async move { sim::benches(&files) })
                .await;
            let _ = view.update_in(c, |s, w, c| {
                if s.revision != version {
                    return;
                }
                s.tests.benches = benches;
                s.tests.discovery = Some(version);
                if s.tests.selected.is_none() && s.tests.results.is_empty() {
                    s.tests.detail.clear();
                }
                if s.tests.waiting && s.tests.auto {
                    s.run_tests(false, w, c);
                }
                c.notify()
            });
        })
        .detach();
    }
    pub fn bench_choices(&self) -> Vec<controls::Entry> {
        let mut rows = vec![(
            "Automatic".into(),
            "Match simulation top".into(),
            Op::ChooseBench(None),
        )];
        for b in &self.tests.benches {
            rows.push((
                b.top.clone(),
                format!("{} · {}", label(&b.path), b.line),
                Op::ChooseBench(Some(b.top.clone())),
            ))
        }
        for d in &self.docs {
            for m in &d.modules {
                if !self.tests.benches.iter().any(|b| b.top == *m) {
                    rows.push((
                        m.clone(),
                        format!("Manual · {}", label(&d.path)),
                        Op::ChooseBench(Some(m.clone())),
                    ))
                }
            }
        }
        rows
    }
    pub fn tests_visible(&self) -> bool {
        self.dock && !self.zoomed && !self.share_open && self.tab == DockTab::Tests
    }
    pub fn show_tests(&mut self, c: &mut Context<Self>) {
        self.tab = DockTab::Tests;
        self.zoomed = false;
        self.show_dock(c);
        self.discover(c);
    }
    pub fn select_bench(&mut self, name: Option<String>, w: &mut Window, c: &mut Context<Self>) {
        self.show_tests(c);
        self.tests.selected = name;
        self.tests.detail = self.tests.chosen(&self.top).unwrap_or_default().to_owned();
        self.tests.error = None;
        if self.tests.auto
            && !self
                .tests
                .results
                .iter()
                .any(|r| r.top == self.tests.detail)
        {
            self.run_tests(false, w, c)
        }
    }
    pub fn changed_top(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.tests.selected.is_none() {
            self.tests.detail.clear();
            if self.tests.auto {
                self.run_tests(false, w, c);
            }
        }
    }
    pub fn toggle_auto(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if self.sharing || self.memory_only {
            return self.error(AUTO_DISABLED.into(), c);
        }
        self.show_tests(c);
        self.tests.auto = !self.tests.auto;
        if self.tests.auto {
            self.run_tests(false, w, c)
        } else {
            self.tests.waiting = false;
            self.tests.queued = None;
        }
    }
    pub fn run_tests(&mut self, all: bool, w: &mut Window, c: &mut Context<Self>) {
        if self.memory_only {
            return self.error(LOCAL_TOOLS.into(), c);
        }
        self.refresh_firmware(w, c);
        self.tests.waiting = false;
        if self.tests.running {
            self.tests.queued = Some(all);
            return;
        }
        self.discover(c);
        let mut tops = vec![];
        if let Some(name) = self.tests.chosen(&self.top) {
            tops.push(name.to_owned());
        }
        if all {
            for b in &self.tests.benches {
                if !tops.contains(&b.top) {
                    tops.push(b.top.clone())
                }
            }
        }
        self.tests.invalidate();
        let Some(chosen) = tops.first() else {
            self.tests.error = Some("No testbench found. Choose a module to run.".into());
            return;
        };
        self.tests.detail = chosen.clone();
        let buffers = self.buffers(c);
        let paths = buffers
            .iter()
            .map(|(path, _)| path.clone())
            .collect::<Vec<_>>();
        if self.tests.directory.is_none() || paths != self.tests.paths {
            match tempfile::tempdir() {
                Ok(dir) => {
                    self.tests.directory = Some(Arc::new(dir));
                    self.tests.paths = paths;
                }
                Err(e) => {
                    self.tests.error = Some(e.to_string());
                    return;
                }
            }
        }
        let dir = self.tests.directory.as_ref().unwrap().clone();
        let root = self.root.clone();
        let cycles = self.cycles;
        self.tests.running = true;
        let token = Arc::new(AtomicBool::new(false));
        self.tests.cancelled = token.clone();
        c.spawn_in(w, async move |view, c| {
            let worker = token.clone();
            let outcome = c
                .background_executor()
                .spawn(async move { execute(&dir, &root, buffers, tops, cycles, &worker) })
                .await;
            let _ = view.update_in(c, |s, w, c| {
                if !Arc::ptr_eq(&token, &s.tests.cancelled) {
                    return;
                }
                s.tests.running = false;
                if !token.load(Ordering::Relaxed) {
                    match outcome {
                        Ok(results) => {
                            if let Some(issue) = results.iter().find(|r| r.verdict != Verdict::Pass)
                            {
                                s.tests.detail = issue.top.clone();
                            }
                            s.tests.results = results
                        }
                        Err(e) => s.tests.error = Some(e.to_string()),
                    }
                }
                if let Some(all) = s.tests.queued.take() {
                    s.run_tests(all, w, c)
                }
                c.notify()
            });
        })
        .detach();
        c.notify()
    }
    pub fn copy_tests(&self, c: &mut App) {
        let log = self
            .tests
            .results
            .iter()
            .map(|r| format!("{} · {:?}\n{}", r.top, r.verdict, r.log))
            .collect::<Vec<_>>()
            .join("\n\n");
        c.write_to_clipboard(ClipboardItem::new_string(log));
    }

    pub fn test_controls(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let tests = &self.tests;
        let choice = tests.chosen(&self.top).unwrap_or("Select bench").to_owned();
        let auto = tests.auto;
        row()
            .gap(px(5.))
            .flex_none()
            .child(
                btn("run-all", Op::RunTests(true), c)
                    .debug_selector(|| "run-tests".into())
                    .bg(t.select)
                    .text_color(t.accent)
                    .child(glyph("play", 13., t.accent))
                    .child(if tests.running {
                        "Running…"
                    } else if tests.results.is_empty() && tests.error.is_none() {
                        "Run all"
                    } else {
                        "Rerun all"
                    })
                    .tooltip(|w, c| Tooltip::new("Run all detected testbenches   ⇧⌘U").build(w, c)),
            )
            .child(icon("add-test", "@plus", "New testbench", Op::NewBench, c))
            .child(
                btn("choose-test", Op::Modal(Popup::Benches), c)
                    .bg(t.bg)
                    .border_1()
                    .border_color(t.rule)
                    .child(div().max_w(px(155.)).truncate().child(choice))
                    .child(glyph("@chevron-down", 12., t.sub))
                    .tooltip(|w, c| {
                        Tooltip::new("Select a testbench without changing the simulation top")
                            .build(w, c)
                    }),
            )
            .child(
                btn("run-test", Op::RunTests(false), c)
                    .child("Run test")
                    .tooltip(|w, c| Tooltip::new("Run with current edits   ⌘U").build(w, c)),
            )
            .child(
                btn("auto-test", Op::AutoTest, c)
                    .when(auto, |b| b.bg(t.select).text_color(t.accent))
                    .child(dot(if auto { t.green } else { t.faint }, 7.))
                    .child(if auto { "Auto on" } else { "Auto off" })
                    .tooltip(|w, c| {
                        Tooltip::new("Run the selected bench after you stop typing for a second")
                            .build(w, c)
                    }),
            )
            .child(icon(
                "copy-tests",
                "@copy",
                "Copy all test logs",
                Op::CopyTests,
                c,
            ))
    }
    fn check_row(
        &self,
        check: &Assertion,
        index: usize,
        c: &Context<Self>,
    ) -> Option<Stateful<Div>> {
        let t = theme(c);
        let file = self.docs.iter().position(|d| d.path == check.path)?;
        let (status, color) = if check.failed != 0 {
            (
                format!("{} failed · {} passed", check.failed, check.passed),
                t.red,
            )
        } else if check.passed == 0 {
            ("Not reached".into(), t.amber)
        } else {
            (format!("{} passed", check.passed), t.green)
        };
        let doc = &self.docs[file];
        let source = doc.editor.read(c).line_text(check.line).trim().to_owned();
        Some(
            btn(("test-line", index), Op::Line(file, check.line), c)
                .w_full()
                .h(px(25.))
                .gap(px(10.))
                .child(dot(color, 7.))
                .child(
                    mono(format!("{}:{}", label(&check.path), check.line))
                        .max_w(px(180.))
                        .text_color(t.accent),
                )
                .child(mono(source).flex_1().min_w_0())
                .child(div().flex_none().text_color(color).child(status))
                .tooltip(|w, c| Tooltip::new("Go to check").build(w, c)),
        )
    }
    pub fn test_body(&self, c: &Context<Self>) -> Div {
        let t = theme(c);
        let tests = &self.tests;
        let mut left = col()
            .id("test-list")
            .flex_none()
            .overflow_y_scroll()
            .w(px(224.))
            .h_full()
            .border_r_1()
            .border_color(t.rule)
            .p(px(6.))
            .gap(px(3.));
        let mut names: Vec<&str> = tests.benches.iter().map(|b| b.top.as_str()).collect();
        if let Some(choice) = tests.chosen(&self.top)
            && !names.contains(&choice)
        {
            names.insert(0, choice)
        }
        for result in &tests.results {
            if !names.contains(&result.top.as_str()) {
                names.push(&result.top)
            }
        }
        let focus = if tests.detail.is_empty() {
            tests.chosen(&self.top).unwrap_or_default()
        } else {
            &tests.detail
        };
        for (i, name) in names.iter().copied().enumerate() {
            let status = tests
                .results
                .iter()
                .find(|r| r.top == name)
                .map(|r| verdict(r.verdict, t));
            let loc = self
                .docs
                .iter()
                .enumerate()
                .find_map(|(i, d)| d.lines.iter().find(|(m, _)| m == name).map(|p| (i, p.1)));
            left = left.child(
                row()
                    .flex_none()
                    .child(
                        btn(("show-test", i), Op::ChooseBench(Some(name.to_owned())), c)
                            .flex_1()
                            .min_w_0()
                            .when(name == focus, |b| b.bg(t.select).text_color(t.accent))
                            .child(dot(
                                status.map(|s| s.1).unwrap_or(t.faint.opacity(0.45)),
                                7.,
                            ))
                            .child(div().truncate().child(name.to_owned())),
                    )
                    .when_some(loc, |b, (file, line)| {
                        b.child(
                            icon(
                                ("test-open", i),
                                "@chevron-right",
                                "Go to testbench",
                                Op::Line(file, line),
                                c,
                            )
                            .size(px(24.)),
                        )
                    }),
            );
        }
        let mut detail = col()
            .id(SharedString::from(format!("test-output-{focus}")))
            .overflow_y_scroll()
            .flex_1()
            .min_w_0()
            .h_full()
            .px(px(13.))
            .py(px(9.))
            .gap(px(3.));
        if let Some(result) = tests.results.iter().find(|r| r.top == focus) {
            let (title, color) = verdict(result.verdict, t);
            detail = detail.child(
                row()
                    .flex_none()
                    .gap(px(10.))
                    .pb(px(3.))
                    .child(
                        div()
                            .text_color(color)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .child(div().truncate().child(result.top.clone()))
                    .child(space())
                    .when(!result.assertions.is_empty(), |b| {
                        b.child(div().text_color(t.sub).child(format!(
                            "{} passed  ·  {} failed  ·  {} unreached",
                            result.passed, result.failed, result.untested
                        )))
                    }),
            );
            for (i, check) in result.assertions.iter().enumerate() {
                if let Some(entry) = self.check_row(check, i, c) {
                    detail = detail.child(entry);
                }
            }
            let mut output = col()
                .id("test-log")
                .overflow_x_scroll()
                .flex_none()
                .pt(px(5.))
                .text_size(px(12.))
                .font_family("Menlo")
                .text_color(t.sub);
            for (i, line) in result.log.lines().take(600).enumerate() {
                let location = self.docs.iter().enumerate().find_map(|(file, d)| {
                    let (_, tail) = line.split_once(&format!("{}:", d.path.display()))?;
                    Some((file, tail.split(':').next()?.parse::<usize>().ok()?))
                });
                output = output.child(
                    div()
                        .id(("test-log-line", i))
                        .whitespace_nowrap()
                        .flex_none()
                        .when(line.contains("%Error") || line.contains("FAIL"), |b| {
                            b.text_color(t.red)
                        })
                        .when_some(location, |b, (file, line)| {
                            b.cursor_pointer().hover(|a| a.underline()).on_click(
                                c.listener(move |s, _, w, c| s.navigate(file, line, 1, w, c)),
                            )
                        })
                        .child(line.to_owned()),
                );
            }
            detail = detail.child(output)
        } else {
            let text = if let Some(error) = &tests.error {
                error.clone()
            } else if tests.waiting {
                "Waiting for edits…".into()
            } else if tests.running {
                "Running testbench in Verilator…".into()
            } else if names.is_empty() {
                "Add a module with its own stimulus, or select a testbench above.".into()
            } else {
                "Run with your current edits. Your live simulation stays in place.".into()
            };
            detail = detail
                .justify_center()
                .items_center()
                .gap(px(10.))
                .text_color(t.sub)
                .child(div().child(text))
                .when(
                    !focus.is_empty() && !tests.running && tests.chosen(&self.top) != Some(focus),
                    |d| {
                        d.child(
                            btn("select-focus", Op::ChooseBench(Some(focus.to_owned())), c)
                                .text_color(t.accent)
                                .child(format!("Select {focus}")),
                        )
                    },
                );
        }
        row().flex_1().min_h_0().child(left).child(detail)
    }
}

#[cfg(test)]
mod tests {
    use super::{Ordering, Suite, execute, sim};
    use std::{fs, sync::atomic::AtomicBool};

    #[test]
    fn bench_choice_prefers_current_design_and_honors_explicit_choice() {
        let source = "module left(input x); endmodule
module right(input x); endmodule
module check_a; left a(0); initial #2 $finish; endmodule
module check_b; right b(0); initial #2 $finish; endmodule";
        let mut suite = Suite::default();
        suite.benches = sim::benches(&[("top.sv".into(), source.to_owned())]);
        assert_eq!(suite.chosen("right"), Some("check_b"));
        assert_eq!(suite.chosen("left"), Some("check_a"));
        suite.selected = Some("check_b".into());
        assert_eq!(suite.chosen("left"), Some("check_b"));
        suite.queued = Some(true);
        let token = suite.cancelled.clone();
        suite.invalidate();
        assert!(token.load(Ordering::Relaxed));
        assert!(suite.queued.is_none());
    }

    #[test]
    fn sibling_modules_in_a_single_unsaved_file_run_independently() {
        if sim::available().is_none() {
            return;
        }
        let project = tempfile::tempdir().unwrap();
        let stage = tempfile::tempdir().unwrap();
        let source = project.path().join("top.sv");
        let saved = "module before; endmodule\n";
        fs::write(&source, saved).unwrap();
        let edits = "// module ignored;\nmodule invert(input x,output y); assign y=~x; endmodule
module check_one;
  wire result;
  invert dut(1'b1,result);
  initial begin #1; assert (!result); $finish; end
endmodule
module check_two;
  wire result;
  invert dut(1'b0,result);
  initial begin #1; assert (!result) else $fatal(1, \"wrong value\"); $finish; end
endmodule";
        assert_eq!(
            sim::module_lines(edits),
            [
                ("invert".to_owned(), 2),
                ("check_one".to_owned(), 3),
                ("check_two".to_owned(), 8)
            ]
        );
        let runs = execute(
            &stage,
            project.path(),
            vec![(source.clone(), edits.into())],
            vec!["check_one".into(), "check_two".into()],
            5,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].verdict, sim::Verdict::Pass, "{}", runs[0].log);
        assert_eq!(runs[1].verdict, sim::Verdict::Fail, "{}", runs[1].log);
        assert_eq!(runs[0].assertions.len(), 1);
        assert_eq!(runs[1].assertions.len(), 1);
        assert_eq!(runs[1].assertions[0].path, source);
        assert_eq!(runs[1].assertions[0].line, 11);
        assert_eq!(fs::read_to_string(source).unwrap(), saved);
    }
}
