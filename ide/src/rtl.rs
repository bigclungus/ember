//! Embedded RTL is a second editor model in the same GPUI focus tree.
//! The software entry, editor selection and CPU are unchanged by an HDL tab.
use super::*;
use ember_latch::{Latch, Op};
use std::path::Path;

impl Ide {
    pub(crate) fn enter_rtl(&mut self, w: &mut Window, cx: &mut Cx) -> Result<Entity<Latch>> {
        self.release_keyboard();
        if self.rtl.is_none() {
            let root = self.project.root.clone();
            if let Some(dir) = &root {
                ensure!(dir.is_dir(), "Reopen the missing project folder");
            }
            let rtl = cx.new(|c| Latch::new_with_account(root, self.account.clone(), w, c));
            cx.observe_in(&rtl, w, |s, view, w, c| {
                if s.rtl.as_ref() != Some(&view) {
                    return;
                }
                let r = view.read(c);
                if s.rtl_active {
                    if let Some(i) = r.tabs().position(|t| t.active) {
                        let index = s.project.tabs.len() + i;
                        if s.rtl_tab != Some(index) {
                            s.tab_scroll.scroll_to_item(index);
                            s.rtl_tab = Some(index);
                        }
                    }
                    if r.panels().0 {
                        s.rtl_files_panel = false;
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
        let rtl = self.rtl.clone().unwrap();
        if !self.rtl_active {
            self.rtl_active = true;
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
        let root = self
            .project
            .root
            .clone()
            .ok_or_else(|| anyhow!("Open a local folder to edit RTL"))?;
        ensure!(
            ember_latch::supports(Path::new(path)),
            "Unsupported RTL file"
        );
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
        if matches!(op, Op::Nav) {
            self.rtl_files_panel = false;
        }
        if matches!(op, Op::Right | Op::Inspect(_)) && self.chat_open {
            self.close_chat(w, cx);
            if matches!(op, Op::Right) && view.read(cx).panels().1 {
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
            Action::ToggleExplorer => {
                self.rtl_files_panel = !self.rtl_files_panel;
                if self.rtl_files_panel && rtl.read(cx).panels().0 {
                    rtl.update(cx, |r, c| r.perform(Op::Nav, w, c));
                }
                return Ok(true);
            }
            Action::Ask(Prompt::Line) => Op::Jump,
            Action::Ask(Prompt::Open)
                if self.project.root.as_deref() != Some(rtl.read(cx).root()) =>
            {
                Op::Modal(ember_latch::Popup::Files)
            }
            Action::ReloadFile => {
                let root = rtl.read(cx).root().to_owned();
                rtl.update(cx, |r, c| r.reload_project(root, w, c))?;
                return Ok(true);
            }
            Action::Export => Op::SaveAs,
            Action::Delete | Action::Ask(Prompt::Rename) => {
                anyhow::bail!("Use the file's project folder to rename or remove an RTL file")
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
