//! Embedded RTL is a second editor model in the same GPUI focus tree.
//! The software entry, editor selection and CPU are unchanged by an HDL tab.
use super::*;
use ember_latch::{Latch, Op};
use std::path::Path;

impl Ide {
    pub(crate) fn ensure_rtl(&mut self, w: &mut Window, cx: &mut Cx) -> Result<Entity<Latch>> {
        if self.rtl.is_none() {
            let root = self.project.root.clone();
            if let Some(dir) = &root {
                ensure!(dir.is_dir(), "Reopen the missing project folder");
            }
            let memory = root.is_none()
                && (self.session.is_some()
                    || self.project.guest
                    || !self.project.rtl_buffers.is_empty());
            let focus = w.focused(cx);
            let rtl = cx.new(|c| {
                if memory {
                    Latch::new_shared(self.account.clone(), w, c)
                } else {
                    Latch::new_with_account(root, self.account.clone(), w, c)
                }
            });
            rtl.update(cx, |r, c| -> Result<()> {
                r.set_sharing(self.session.is_some(), c);
                if memory {
                    r.apply_shared_sources(&self.project.rtl_buffers, w, c)?;
                }
                Ok(())
            })?;
            if let Some(focus) = focus {
                focus.focus(w, cx);
            }
            self.rtl_revision = rtl.read(cx).shared_revision();
            cx.subscribe_in(&rtl, w, |s, _, event: &ember_latch::NewSource, w, c| {
                s.ask(Prompt::New, &event.0, w, c);
            })
            .detach();
            cx.subscribe_in(&rtl, w, |s, _, _: &ember_latch::SaveWorkspace, w, c| {
                s.act(Action::SaveAll, w, c);
            })
            .detach();
            cx.subscribe_in(&rtl, w, |s, _, event: &ember_latch::SharedHistory, w, c| {
                s.shared_history(event.0, w, c);
            })
            .detach();
            cx.subscribe_in(&rtl, w, |s, _, _: &ember_latch::ShowDock, _, c| {
                if s.rtl_active && s.panel == Panel::Share {
                    s.panel = Panel::Output;
                    c.notify();
                }
            })
            .detach();
            cx.observe_in(&rtl, w, |s, view, w, c| {
                if s.rtl.as_ref() != Some(&view) {
                    return;
                }
                s.capture_rtl(c);
                let r = view.read(c);
                if s.rtl_active {
                    if let Some((i, tab)) = r.tabs().enumerate().find(|(_, t)| t.active) {
                        let target = (s.project.tabs.len() + i, tab.path);
                        if s.rtl_tab.as_ref() != Some(&target) || s.rtl_root != r.root() {
                            s.tab_scroll.scroll_to_item(target.0);
                            if r.is_shared_guest() || s.project.root.as_deref() == Some(r.root()) {
                                s.file_tree.reveal(&target.1, &mut s.collapsed);
                            } else {
                                s.file_tree.reveal_external(&target.1, &mut s.collapsed);
                            }
                            s.rtl_tab = Some(target);
                        }
                    }
                    if s.rtl_root != r.root() {
                        s.rtl_root = r.root().to_owned();
                        w.set_window_title(&format!(
                            "{}  ·  RTL  ·  Ember",
                            r.root().file_name().unwrap_or_default().to_string_lossy()
                        ));
                    }
                }
                c.notify();
            })
            .detach();
            self.rtl = Some(rtl);
        }
        Ok(self.rtl.clone().unwrap())
    }

    pub(crate) fn enter_rtl(&mut self, w: &mut Window, cx: &mut Cx) -> Result<Entity<Latch>> {
        self.release_keyboard();
        let rtl = self.ensure_rtl(w, cx)?;
        if !self.rtl_active {
            self.rtl_active = true;
            self.update_rtl_peers(cx);
            if rtl.read(cx).is_shared_guest()
                && rtl.read(cx).tabs().next().is_none()
                && let Some(first) = self.project.first_rtl_source()
            {
                rtl.update(cx, |r, c| {
                    r.select_path(Path::new(""), Path::new(first), None, w, c)
                })?;
            }
            self.rtl_root.clear();
            self.rtl_tab = None;
            self.rtl_message = None;
            self.dragging = None;
            w.set_window_title(&format!("{}  ·  RTL  ·  Ember", self.project.name));
            if rtl.read(cx).tabs().next().is_none() {
                self.focus.focus(w, cx);
            }
            rtl.update(cx, |r, c| {
                r.resume(w, c);
                c.notify()
            });
        }
        cx.notify();
        Ok(rtl)
    }
    pub(crate) fn leave_rtl(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.rtl_active {
            return;
        }
        self.rtl_active = false;
        self.rtl_tab = None;
        self.dragging = None;
        if let Some(rtl) = &self.rtl {
            rtl.update(cx, |r, c| {
                if r.modal_open() {
                    r.perform(Op::Dismiss, w, c)
                }
                r.suspend(w, c)
            });
        }
        w.set_window_title(&format!("{}  ·  Ember", self.project.name));
        if let Some(i) = self
            .project
            .tabs
            .iter()
            .position(|p| *p == self.project.active)
        {
            self.tab_scroll.scroll_to_item(i)
        }
        // A disk refresh can change the active source while RTL has focus.
        if self.current().is_none() && !self.project.active.is_empty() {
            self.open(&self.project.active.clone(), None, w, cx);
        } else {
            self.focus_editor(w, cx);
        }
    }
    pub(crate) fn switchable_rtl(&self, cx: &App) -> Result<()> {
        if let Some(r) = &self.rtl {
            ensure!(
                !r.read(cx).dirty(),
                "Save RTL edits before switching projects"
            );
            ensure!(
                !r.read(cx).flash_active() && self.flash.is_none(),
                "Wait for Build & Flash to finish"
            );
        }
        Ok(())
    }
    pub(crate) fn rtl_notice(&mut self, msg: impl ToString, cx: &mut Cx) {
        let msg = msg.to_string();
        self.log(&msg);
        self.rtl_message = Some(msg);
        cx.notify()
    }
    pub(crate) fn open_hdl(
        &mut self,
        path: &str,
        new: bool,
        line: Option<usize>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(project::valid_rtl(path), "Unsupported RTL file");
        if new {
            self.project.validate_document(path)?;
        }
        let Some(root) = self.project.root.clone() else {
            if new {
                let file = Path::new(path);
                let source = if file
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("tb_"))
                {
                    ember_latch::bench_template(file)
                } else {
                    ember_latch::template(file)
                };
                self.write_memory_rtl(path, source, w, cx)?;
            }
            let view = self.enter_rtl(w, cx)?;
            view.update(cx, |r, c| {
                r.select_path(Path::new(""), Path::new(path), line, w, c)
            })?;
            self.file_tree.reveal(path, &mut self.collapsed);
            return Ok(());
        };
        let file = project::destination(&root, path, new)?;
        let view = self.enter_rtl(w, cx)?;
        view.update(cx, |r, c| -> Result<()> {
            if r.root() != root {
                r.reload_project(root.clone(), w, c)?;
            }
            if new {
                r.create_source(file, w, c)
            } else {
                r.select_path(&root, &file, line, w, c)
            }
        })?;
        if new {
            self.project.rtl_files.insert(path.into());
        }
        self.file_tree.reveal(path, &mut self.collapsed);
        Ok(())
    }
    pub(crate) fn open_external_rtl(&mut self, path: &str, w: &mut Window, cx: &mut Cx) {
        // An example or separately loaded RTL project can have names in common
        // with workspace files. Only select documents in that design.
        let Some(rtl) = self.rtl.as_ref().filter(|_| self.rtl_active) else {
            return;
        };
        let design = rtl.read(cx);
        if design.is_shared_guest() || self.project.root.as_deref() == Some(design.root()) {
            return;
        }
        let tab = design.documents().find(|t| t.path == path);
        if let Some(tab) = tab {
            self.act(Action::RtlOp(Op::Tab(tab.index)), w, cx);
        }
    }

    pub(crate) fn close_hdl(&mut self, index: usize, w: &mut Window, cx: &mut Cx) {
        let Some(r) = self.rtl.clone() else { return };
        let last = r.read(cx).tabs().count() == 1;
        let was_active = self.rtl_active;
        r.update(cx, |s, c| s.close_document(index, w, c));
        if last && was_active {
            self.leave_rtl(w, cx)
        }
        if !was_active {
            self.focus_editor(w, cx);
        }
    }
    pub(crate) fn run_rtl(&mut self, op: Op, w: &mut Window, cx: &mut Cx) -> Result<()> {
        let view = self.enter_rtl(w, cx)?;
        if matches!(op, Op::Right | Op::Inspect(_)) && self.chat_open {
            self.close_chat(w, cx);
            if matches!(op, Op::Right) && view.read(cx).panels().0 {
                return Ok(());
            }
        }
        self.rtl_message = None;
        view.update(cx, |r, c| r.perform(op, w, c));
        Ok(())
    }
    // Route menu commands too. Never let an RTL shortcut operate on the
    // hidden software editor, or turn F10 into two steps.
    pub(crate) fn rtl_action(&mut self, a: &Action, w: &mut Window, cx: &mut Cx) -> Result<bool> {
        if !self.rtl_active {
            return Ok(false);
        }
        let rtl = self.rtl.clone().unwrap();
        let op = match a {
            Action::Close => {
                let i = rtl.read(cx).active_index();
                self.close_hdl(i, w, cx);
                return Ok(true);
            }
            Action::Save if rtl.read(cx).is_shared_guest() => {
                self.act(Action::SaveAll, w, cx);
                return Ok(true);
            }
            Action::Save => Op::Save,
            Action::Build => Op::Build,
            Action::Step(_) => Op::Step,
            Action::Debug => Op::Restart,
            Action::Run => Op::Run,
            Action::Stop | Action::Pause => {
                rtl.update(cx, |r, c| {
                    r.pause();
                    c.notify();
                });
                return Ok(true);
            }
            Action::Tests => Op::RunTests(false),
            Action::Breakpoint => Op::ToggleBreak,
            Action::Definition => Op::Definition,
            Action::ToggleInspector => Op::Right,
            Action::Ask(Prompt::Line) => Op::Jump,
            Action::Ask(Prompt::Open)
                if !rtl.read(cx).is_shared_guest()
                    && self.project.root.as_deref() != Some(rtl.read(cx).root()) =>
            {
                Op::Modal(ember_latch::Popup::Files)
            }
            Action::ReloadFile => {
                ensure!(
                    !rtl.read(cx).is_shared_guest() && self.session.is_none(),
                    "Reload outside the shared session"
                );
                let root = rtl.read(cx).root().to_owned();
                rtl.update(cx, |r, c| r.reload_project(root, w, c))?;
                return Ok(true);
            }
            Action::Export => Op::SaveAs,
            Action::Delete | Action::Ask(Prompt::Rename) => {
                anyhow::bail!("Use the file's project folder to rename or remove an RTL file")
            }
            Action::Panel(Panel::Share) => return Ok(false),
            Action::Panel(Panel::Output) if self.panel == Panel::Share => {
                self.panel = Panel::Output;
                cx.notify();
                return Ok(true);
            }
            Action::Panel(_)
            | Action::Split
            | Action::History
            | Action::Docs
            | Action::CopyAssembly
            | Action::Value
            | Action::Ask(Prompt::Symbols | Prompt::Address | Prompt::Speed | Prompt::Value) => {
                self.leave_rtl(w, cx);
                return Ok(false);
            }
            _ => return Ok(false),
        };
        self.run_rtl(op, w, cx)?;
        Ok(true)
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn rtl_tabs_share_a_window_and_keep_software_entry(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("main.mbr"), "fn main() {}").unwrap();
    std::fs::write(
        folder.path().join("top.sv"),
        "module top(input clk); endmodule\n",
    )
    .unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, c)
    });
    cx.simulate_resize(size(px(950.), px(590.)));
    cx.simulate_keystrokes("ctrl-p");
    cx.simulate_input("top.sv");
    cx.simulate_keystrokes("enter");
    let rtl = cx.read(|c| {
        let s = ide.read(c);
        assert!(s.rtl_active);
        assert_eq!(s.project.entry, "main.mbr");
        assert_eq!(s.project.active, "main.mbr");
        assert_eq!(c.windows().len(), 1);
        s.rtl.clone().unwrap()
    });
    cx.simulate_input("// updated");
    cx.read(|c| assert!(rtl.read(c).dirty()));
    cx.simulate_keystrokes("ctrl-shift-f");
    cx.simulate_input("updated");
    cx.read(|c| {
        assert!(
            ide.read(c)
                .choices(c)
                .iter()
                .any(|(_, a)| matches!(a,Action::Jump(loc) if loc.path=="top.sv"))
        )
    });
    cx.simulate_keystrokes("escape ctrl-tab");
    cx.read(|c| {
        let s = ide.read(c);
        assert!(!s.rtl_active);
        assert!(s.switchable_rtl(c).is_err());
        assert_eq!(s.project.active, "main.mbr");
    });
    cx.simulate_keystrokes("ctrl-tab ctrl-s");
    cx.read(|c| {
        assert!(ide.read(c).rtl_active);
        assert!(!rtl.read(c).dirty());
        assert!(
            std::fs::read_to_string(folder.path().join("top.sv"))
                .unwrap()
                .contains("updated")
        );
    });
    cx.simulate_keystrokes("f1");
    cx.simulate_input("Build & Flash");
    cx.read(|c| {
        assert!(
            ide.read(c)
                .choices(c)
                .iter()
                .any(|(_, a)| matches!(a, Action::Flash))
        )
    });
    cx.simulate_keystrokes("escape");
    cx.update(|w, c| ide.update(c, |s, c| s.act(Action::Lab, w, c)));
    cx.simulate_keystrokes("ctrl-w");
    cx.read(|c| {
        let s = ide.read(c);
        assert!(!s.rtl_active);
        assert_eq!(s.project.active, "main.mbr");
        assert_eq!(c.windows().len(), 1);
    });
}

#[cfg(all(test, debug_assertions, feature = "ui-tests"))]
#[gpui::test]
fn mixed_explorer_switches_editors_without_moving_the_tree(cx: &mut gpui::TestAppContext) {
    use gpui::Modifiers;
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("main.mbr"), "fn main() {}").unwrap();
    std::fs::create_dir(folder.path().join("rtl")).unwrap();
    std::fs::write(folder.path().join("rtl/top.sv"), "module top; endmodule\n").unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        let mut s = Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, c);
        s.activity_bar = true;
        s
    });
    cx.simulate_resize(size(px(1440.), px(900.)));
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, c| w.draw(c).clear(c));
        cx.read(|c| ide.read(c).tab_scroll.bounds())
    };
    let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
        let bounds = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        cx.simulate_click(bounds.center(), Modifiers::none());
    };
    let software = draw(cx);
    let tree = cx.debug_bounds("file-rtl/top.sv").unwrap();
    assert!(cx.debug_bounds("local-history").unwrap().top() >= software.bottom());
    assert!(cx.debug_bounds("rtl-loop").is_none());
    click(cx, "file-rtl/top.sv");
    let hardware = draw(cx);
    assert_eq!(software.left(), hardware.left());
    assert_eq!(tree, cx.debug_bounds("file-rtl/top.sv").unwrap());
    assert!(cx.debug_bounds("rtl").is_none());
    assert!(cx.debug_bounds("rtl-design").is_some());
    assert!(cx.debug_bounds("local-history").is_none());
    let mut last = px(0.);
    for id in ["rtl-prev", "rtl-next", "rtl-restart", "rtl-loop", "run"] {
        let button = cx.debug_bounds(id).unwrap();
        assert!(
            button.bottom() <= hardware.top() && button.left() >= last,
            "{id}"
        );
        last = button.right();
    }
    let looped = |cx: &mut gpui::VisualTestContext| {
        cx.read(|c| ide.read(c).rtl.as_ref().unwrap().read(c).looped())
    };
    let before = looped(cx);
    click(cx, "rtl-loop");
    draw(cx);
    assert_ne!(looped(cx), before);
    click(cx, "rtl-loop");
    assert_eq!(looped(cx), before);
    let top = cx.debug_bounds("tab-rtl/top.sv").unwrap();
    assert!(top.size.width < hardware.size.width / 2.);
    cx.read(|c| {
        let s = ide.read(c);
        assert!(s.rtl_active);
        let right = s.rtl.as_ref().unwrap().read(c).inspector_width();
        if right > 0. {
            assert_eq!(hardware.right(), px(1440. - right));
        }
    });
    cx.simulate_input("// draft");
    click(cx, "file-main.mbr");
    assert_eq!(software, draw(cx));
    assert!(cx.debug_bounds("rtl-design").is_none());
    cx.read(|c| {
        let s = ide.read(c);
        assert!(!s.rtl_active);
        assert!(s.rtl.as_ref().unwrap().read(c).dirty());
        assert_eq!(s.project.entry, "main.mbr");
    });
    click(cx, "tab-rtl/top.sv");
    draw(cx);
    click(cx, "files");
    draw(cx);
    assert!(cx.debug_bounds("file-main.mbr").is_none());
    click(cx, "tab-main.mbr");
    draw(cx);
    assert!(cx.debug_bounds("file-main.mbr").is_none());
    cx.simulate_keystrokes("ctrl-1");
    assert_eq!(software, draw(cx));
}
