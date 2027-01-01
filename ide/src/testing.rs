//! Software counterpart of Latch's Tests dock. Keep the last report with
//! its source locations so a build or a mode switch cannot replace it.
use super::*;
use crate::engine::TestResults;

#[derive(Default)]
pub(crate) struct TestPanel {
    pub(crate) stale: bool,
    pub(crate) error: Option<String>,
    pub(crate) results: Option<TestResults>,
    selected: usize,
}

impl TestPanel {
    pub(crate) fn finish(&mut self, report: TestResults) {
        self.selected = report
            .rows
            .iter()
            .position(|row| row.failure.is_some())
            .unwrap_or_default();
        self.results = Some(report);
    }
}

impl Ide {
    pub(crate) fn run_tests(&mut self) {
        self.panel = Panel::Tests;
        if self.busy() || !ember(&self.project.entry) {
            return;
        }
        // A pending check is separate from the test report. If we supersede
        // an in-flight check, refresh the editor diagnostics after the run.
        if self.work == Work::Check {
            self.pending = Some(Instant::now());
        }
        self.tests = TestPanel::default();
        self.work = Work::Tests;
        self.status = "Running tests…".into();
        self.engine.send(Command::Tests {
            files: self.project.files.clone(),
            entry: self.project.entry.clone(),
        });
    }

    pub(super) fn test_indicator(&self) -> Option<u32> {
        if self.work == Work::Tests {
            return Some(ORANGE);
        }
        let color = if self.tests.error.is_some() {
            RED
        } else {
            let results = self.tests.results.as_ref()?;
            if results.rows.is_empty() {
                return None;
            }
            if results.rows.iter().any(|r| r.failure.is_some()) {
                RED
            } else {
                GREEN
            }
        };
        Some(if self.tests.stale { MUTED } else { color })
    }

    pub(super) fn test_controls(&self, cx: &mut Cx) -> Div {
        let has_report = self.tests.results.is_some() || self.tests.error.is_some();
        let label = if self.work == Work::Tests {
            "Running…"
        } else if has_report {
            "Rerun all"
        } else {
            "Run all"
        };
        let available = ember(&self.project.entry) && !self.busy();
        let color = if available { ORANGE } else { MUTED };
        let run = hit("run-tests", cx, |s, w, cx| s.act(Action::Tests, w, cx))
            .debug_selector(|| "run-tests".into())
            .rounded(px(4.))
            .px_2()
            .gap_1()
            .h(px(26.))
            .text_color(rgb(color))
            .bg(rgb(ACTIVE))
            .when(available, |b| b.hover(|b| b.bg(rgb(HOVER))))
            .tooltip(tip("Run all @test cases with current edits"))
            .child(glyph("play", 13., color))
            .child(label);
        row().flex_none().gap_1().child(run).when(has_report, |b| {
            b.child(tool(
                "copy-tests",
                "copy",
                "Copy test log",
                cx,
                |s, _, cx| {
                    let log = s
                        .tests
                        .results
                        .as_ref()
                        .map(TestResults::log)
                        .or_else(|| s.tests.error.clone());
                    if let Some(log) = log {
                        cx.write_to_clipboard(ClipboardItem::new_string(log));
                    }
                },
            ))
        })
    }

    pub(super) fn test_body(&self, cx: &mut Cx) -> Div {
        let report = self.tests.results.as_ref();
        let entry = report.map_or(&self.project.entry, |r| &r.entry);
        let summary: &str = if self.work == Work::Tests {
            "Running tests…"
        } else if let Some(error) = &self.tests.error {
            error
        } else if let Some(report) = report {
            &report.summary
        } else if !ember(entry) {
            "Select an Ember application or library entry to run tests."
        } else if self.busy() {
            "Waiting for the compiler…"
        } else {
            "Run all to test the current edits, including unsaved changes."
        };
        let mut details = col()
            .id(("test-details", self.tests.selected))
            .h_full()
            .flex_1()
            .min_w_0()
            .overflow_scroll()
            .gap_2()
            .p_3()
            .child(div().text_color(rgb(MUTED)).child(entry.clone()))
            .child(
                div()
                    .text_color(rgb(self.test_indicator().unwrap_or(TEXT)))
                    .child(summary.to_owned()),
            )
            .when(
                self.tests.stale && (report.is_some() || self.tests.error.is_some()),
                |b| {
                    b.child(
                        div()
                            .text_color(rgb(ORANGE))
                            .child("Files changed since this run."),
                    )
                },
            );
        let body = row().size_full().text_size(px(12.));
        let Some(report) = report.filter(|r| !r.rows.is_empty()) else {
            return body.child(details);
        };
        let mut list = col()
            .id("test-list")
            .h_full()
            .flex_none()
            .w(px(224.))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(EDGE))
            .p(px(6.))
            .gap(px(3.));
        for (i, test) in report.rows.iter().enumerate() {
            let selected = i == self.tests.selected;
            let color = if test.failure.is_some() { RED } else { GREEN };
            let source = test.at.clone();
            list = list.child(
                row()
                    .flex_none()
                    .child(
                        hit(format!("test-{i}"), cx, move |s, _, _| s.tests.selected = i)
                            .flex_1()
                            .min_w_0()
                            .h(px(25.))
                            .rounded(px(4.))
                            .gap_2()
                            .px_2()
                            .hover(|b| b.bg(rgb(HOVER)))
                            .when(selected, |b| b.bg(rgb(ACTIVE)).text_color(rgb(ORANGE)))
                            .tooltip(tip(test.name.clone()))
                            .child(div().flex_none().size(px(7.)).rounded_full().bg(rgb(color)))
                            .child(div().truncate().child(test.name.clone())),
                    )
                    .child(tool(
                        format!("test-source-{i}"),
                        "chevron-right",
                        "Go to source",
                        cx,
                        move |s, w, cx| s.act(Action::Jump(source.clone()), w, cx),
                    )),
            );
            if selected {
                let at = &test.at;
                let target = at.clone();
                details = details
                    .child(div().text_color(rgb(color)).child(test.name.clone()))
                    .child(
                        hit("test-location", cx, move |s, w, cx| {
                            s.act(Action::Jump(target.clone()), w, cx)
                        })
                        .text_color(rgb(ORANGE))
                        .hover(|b| b.underline())
                        .tooltip(tip("Go to source"))
                        .child(format!("{}:{}:{}", at.path, at.line, at.col)),
                    )
                    .child(output_text(
                        i,
                        test.failure.clone().unwrap_or_else(|| "Passed".into()),
                        &self.focus,
                    ));
            }
        }
        body.child(list).child(details)
    }
}

#[cfg(all(test, debug_assertions, feature = "ui-tests"))]
#[gpui::test]
fn tests_rail_opens_each_dock_without_running(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(
        folder.path().join("main.mbr"),
        "fn main() {}\n@test fn addition() { assert(1 + 1 == 2, \"addition\"); }",
    )
    .unwrap();
    std::fs::write(folder.path().join("top.sv"), "module top; endmodule\n").unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        let mut ide =
            Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, c);
        ide.activity_bar = true;
        ide
    });
    cx.simulate_resize(size(px(1200.), px(720.)));
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        cx.run_until_parked();
        cx.update(|w, c| w.draw(c).clear(c));
        let button = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} missing"));
        cx.simulate_click(button.center(), gpui::Modifiers::none());
    };
    click(cx, "tests");
    cx.read(|c| {
        let s = ide.read(c);
        assert!(s.panel == Panel::Tests && s.work != Work::Tests);
        assert!(s.tests.results.is_none());
    });
    click(cx, "run-tests");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let done = cx.update(|w, c| {
            ide.update(c, |s, c| {
                s.poll(w, c);
                assert!(Instant::now() < deadline, "{}", s.status);
                s.work != Work::Tests
            })
        });
        if done {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    cx.read(|c| {
        let s = ide.read(c);
        assert!(s.panel == Panel::Tests);
        assert_eq!(s.test_indicator(), Some(GREEN));
        assert_eq!(
            s.tests.results.as_ref().unwrap().summary,
            "1/1 tests passed"
        );
    });
    click(cx, "RTL");
    click(cx, "tests");
    cx.read(|c| {
        let s = ide.read(c);
        assert!(s.rtl_active && s.rtl.as_ref().unwrap().read(c).tests_visible());
    });
    cx.run_until_parked();
    cx.update(|w, c| w.draw(c).clear(c));
    assert!(cx.debug_bounds("run-tests").is_some());
    click(cx, "Software");
    cx.read(|c| {
        let s = ide.read(c);
        assert!(!s.rtl_active && s.panel == Panel::Tests);
        assert_eq!(s.test_indicator(), Some(GREEN));
    });
}
