use super::*;
pub(crate) use crate::selection::map_selection;
use crate::ui::{
    ACTIVE, BASE, BG, EDGE, GREEN, MUTED, ORANGE, RED, TEXT, col, command, glyph, row, tip,
};

impl Ide {
    pub(crate) fn share_panel(&self, cx: &mut Cx) -> Div {
        let live = self.session.is_some();
        let connected = self.session.as_ref().is_some_and(share::Session::connected);
        let name = row()
            .id("peer-name")
            .min_w_0()
            .max_w(px(176.))
            .px_2()
            .h(px(26.))
            .rounded(px(4.))
            .cursor_pointer()
            .gap_2()
            .hover(|r| r.bg(rgb(ACTIVE)))
            .child(glyph("account", 15., MUTED))
            .child(div().min_w_0().truncate().child(self.name.clone()))
            .child(glyph("edit", 13., MUTED))
            .tooltip(tip("Change display name"))
            .on_click(cx.listener(|s, _, w, cx| s.ask(Prompt::Name, &s.name.clone(), w, cx)));
        let mut controls = row()
            .flex_none()
            .w_full()
            .flex_wrap()
            .gap_2()
            .px_2()
            .py_1()
            .bg(rgb(BASE))
            .border_b_1()
            .border_color(rgb(EDGE))
            .child(name)
            .child(div().flex_1());
        if live {
            if connected {
                controls = controls.child(command(
                    "share-copy",
                    "copy",
                    "Copy invite link",
                    cx,
                    |s, _, cx| {
                        if let Some(session) =
                            s.session.as_ref().filter(|session| session.connected())
                        {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                session.link().to_owned(),
                            ));
                            s.status = "Invitation copied".into();
                            cx.notify();
                        }
                    },
                ));
            }
            controls = controls.child(
                command(
                    "share-stop",
                    if self.project.guest {
                        "sign-out"
                    } else {
                        "debug-stop"
                    },
                    if self.project.guest {
                        "Leave"
                    } else {
                        "Stop sharing"
                    },
                    cx,
                    |s, _, cx| {
                        s.stop_sharing(cx);
                        s.share_status = if s.project.guest {
                            "Left the session"
                        } else {
                            "Sharing stopped"
                        }
                        .into();
                        cx.notify();
                    },
                )
                .text_color(rgb(RED)),
            );
        } else {
            if !self.project.guest {
                controls = controls.child(command(
                    "share-start",
                    "broadcast",
                    "Start sharing",
                    cx,
                    |s, w, cx| {
                        if let Err(e) = s.start_sharing(w, cx) {
                            s.error(e);
                        }
                        cx.notify();
                    },
                ));
            }
            controls = controls.child(command(
                "share-join",
                "link",
                "Join with link",
                cx,
                |s, w, cx| s.ask(Prompt::Join, "", w, cx),
            ));
        }
        if self.project.guest
            && (self.project.workspace_paths().next().is_some() || !self.project.dirs.is_empty())
        {
            controls = controls.child(command(
                "share-fork",
                "repo-forked",
                "Fork to workspace",
                cx,
                |s, w, cx| s.ask(Prompt::Fork, "", w, cx),
            ));
        }

        let notice = if self.project.guest {
            "Shared files stay in memory. Fork to keep a copy. Review shared TypeScript before running it."
        } else if self.rtl_active
            && self.project.root.is_none()
            && self
                .rtl
                .as_ref()
                .is_some_and(|r| !r.read(cx).is_shared_guest())
        {
            "Start sharing copies the displayed RTL design into this workspace. Anyone with the link can edit the workspace, including that copy."
        } else if self.project.root.is_some() {
            "Anyone with the link can edit every file, including unsaved changes. Automatic disk updates pause while sharing. Use Refresh Folder to include external changes and Save to write to disk."
        } else {
            "Anyone with the link can edit every file, including unsaved changes."
        };
        let mut body = col().flex_none().p_3().gap_2().child(
            row()
                .gap_2()
                .flex_none()
                .child(glyph(
                    if self.project.guest {
                        "warning"
                    } else {
                        "info"
                    },
                    15.,
                    if self.project.guest { ORANGE } else { MUTED },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(rgb(MUTED))
                        .child(notice),
                ),
        );
        if !self.share_status.is_empty() {
            body = body.child(
                row()
                    .gap_2()
                    .flex_none()
                    .child(
                        div()
                            .size(px(6.))
                            .mx_1()
                            .rounded_full()
                            .bg(rgb(if connected {
                                GREEN
                            } else if live {
                                ORANGE
                            } else {
                                MUTED
                            })),
                    )
                    .child(div().flex_1().min_w_0().child(self.share_status.clone())),
            );
        }
        if connected {
            body = body.child(
                row()
                    .h(px(29.))
                    .flex_none()
                    .gap_2()
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("COLLABORATORS")
                    .child(self.peers.len().to_string()),
            );
            if self.peers.is_empty() {
                body = body.child(
                    div()
                        .flex_none()
                        .text_color(rgb(MUTED))
                        .child("Copy the invite link to bring someone into this session."),
                );
            }
        }
        for (i, peer) in self.peers.iter().filter(|_| connected).enumerate() {
            let path = peer.path.clone();
            let offset = peer.offset;
            let mut item = row()
                .id(("share-peer", i))
                .h(px(27.))
                .flex_none()
                .gap_2()
                .px_2()
                .rounded(px(4.))
                .child(glyph("person", 14., GREEN))
                .child(
                    div()
                        .max_w(px(170.))
                        .truncate()
                        .text_color(rgb(TEXT))
                        .child(peer.name.clone()),
                );
            if self.project.workspace_paths().any(|p| p == &path) {
                item = item
                    .cursor_pointer()
                    .hover(|r| r.bg(rgb(ACTIVE)))
                    .tooltip(tip(format!("Go to {} in {}", peer.name, path)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(MUTED))
                            .child(path.clone()),
                    )
                    .child(glyph("arrow-right", 14., MUTED))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.follow_peer(&path, offset, w, cx);
                    }));
            }
            body = body.child(item);
        }
        col()
            .size_full()
            .min_w_0()
            .text_size(px(12.))
            .bg(rgb(BG))
            .child(
                col()
                    .id("sharing-details")
                    .size_full()
                    .overflow_y_scroll()
                    .child(controls)
                    .child(body),
            )
    }

    fn start_sharing(&mut self, w: &mut Window, cx: &mut Cx) -> Result<()> {
        // If RTL is showing a separate example there may be two different
        // projects on screen. Don't publish arbitrary external folders.
        let mut snapshot = self.workspace_snapshot(cx)?;
        let mut active = None;
        if let Some(view) = self.rtl.as_ref().map(|r| r.read(cx))
            && !view.is_shared_guest()
            && self.project.root.as_deref() != Some(view.root())
        {
            self.switchable_rtl(cx)?;
            if self.rtl_active {
                ensure!(
                    self.project.root.is_none() && snapshot.rtl_buffers.is_empty(),
                    "Open this design as the workspace folder to share it"
                );
                active = view.active_cursor(cx);
                snapshot.set_rtl_buffers(view.search_sources(cx));
                snapshot.checked_dirs(None, None)?;
            }
            self.leave_rtl(w, cx);
            self.rtl = None;
        }
        let files = snapshot
            .workspace_files()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        share::validate(&files)?;
        if self.project.root.is_some() {
            let view = self.ensure_rtl(w, cx)?;
            ensure!(
                Some(view.read(cx).root()) == self.project.root.as_deref(),
                "Cannot open the workspace RTL files"
            );
            view.update(cx, |r, c| {
                r.disable_auto();
                r.add_workspace_sources(&snapshot.rtl_files, w, c)
            })?;
            ensure!(
                view.read(cx).search_sources(cx) == snapshot.rtl_buffers,
                "RTL sources changed. Refresh the folder and try sharing again."
            );
        }
        let session = share::Session::host(&self.name, &files, &self.project.entry)
            .map_err(anyhow::Error::msg)?;
        self.folders.cancel_scan();
        self.project.set_rtl_buffers(snapshot.rtl_buffers);
        self.session = Some(session);
        self.share_status = "Connecting…".into();
        self.peers.clear();
        if let Some(view) = &self.rtl {
            view.update(cx, |r, c| r.set_sharing(true, c));
            self.rtl_revision = view.read(cx).shared_revision();
        }
        if let Some((path, offset)) = active {
            self.follow_peer(&path, offset, w, cx);
            self.project.autosave()?;
        }
        Ok(())
    }

    fn stop_sharing(&mut self, cx: &mut Cx) {
        if let Some(session) = self.session.take() {
            self.folders.cancel_scan();
            session.stop();
        }
        if let Some(view) = &self.rtl {
            view.update(cx, |r, c| r.set_sharing(false, c));
        }
        if self.project.root.is_some() {
            self.project.rtl_buffers.clear();
        }
        self.peers.clear();
        self.marks(cx);
        self.update_rtl_peers(cx);
    }

    pub(crate) fn update_rtl_peers(&self, cx: &mut Cx) {
        if let Some(r) = &self.rtl {
            let peers = self
                .peers
                .iter()
                .filter(|p| self.project.rtl_files.contains(&p.path))
                .map(|p| (p.path.clone(), p.name.clone(), p.offset))
                .collect::<Vec<_>>();
            r.update(cx, |r, c| r.set_peer_cursors(&peers, c));
        }
    }

    fn follow_peer(&mut self, path: &str, offset: usize, w: &mut Window, cx: &mut Cx) {
        if !self.project.workspace_paths().any(|p| p == path) {
            return;
        }
        self.open(path, None, w, cx);
        if self.rtl_active {
            if let Some(r) = &self.rtl
                && r.read(cx).active_cursor(cx).is_some_and(|(p, _)| p == path)
            {
                r.update(cx, |r, c| r.jump_to_cursor(offset, w, c));
            }
        } else if let Some(ed) = self.current() {
            ed.update(cx, |ed, cx| {
                let byte = ed.text().offset_utf16_to_offset(offset);
                ed.set_cursor_position(ed.text().offset_to_position(byte), w, cx);
            });
        }
    }

    fn workspace_cursor(&self, cx: &App) -> Option<(String, usize)> {
        if self.rtl_active {
            return self
                .rtl
                .as_ref()?
                .read(cx)
                .active_cursor(cx)
                .filter(|(path, _)| self.project.rtl_files.contains(path));
        }
        let path = &self.project.active;
        if !self.project.files.contains_key(path) {
            return None;
        }
        let ed = self.editors.get(path)?.read(cx);
        Some((path.clone(), ed.text().offset_to_offset_utf16(ed.cursor())))
    }

    pub(crate) fn sync_shared(&mut self, cx: &mut Cx) {
        if self.session.is_none() {
            return;
        }
        let (path, offset) = self.workspace_cursor(cx).unwrap_or_default();
        let files = self
            .project
            .workspace_files()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let session = self.session.as_mut().unwrap();
        session.presence(&path, offset);
        if let Err(e) = session.sync(&files, &self.project.entry) {
            self.error(e);
        }
    }

    pub(crate) fn poll_share(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.session.is_none() {
            return;
        }
        self.capture_rtl(cx);
        let (path, offset) = self.workspace_cursor(cx).unwrap_or_default();
        let session = self.session.as_mut().unwrap();
        session.set_name(&self.name);
        session.presence(&path, offset);
        for _ in 0..12 {
            let Some(event) = self.session.as_mut().and_then(share::Session::poll) else {
                break;
            };
            match event {
                share::Event::Status(status) => self.share_status = status,
                share::Event::Peers(peers) => {
                    self.peers = peers;
                    self.update_rtl_peers(cx);
                    self.marks(cx);
                }
                share::Event::Ended(reason) => {
                    self.stop_sharing(cx);
                    self.share_status = reason;
                    self.panel = Panel::Share;
                }
                share::Event::Project(files, entry) => {
                    self.merge_shared(files, entry, "Shared edit", w, cx)
                }
            }
            cx.notify();
        }
    }

    pub(crate) fn shared_history(&mut self, redo: bool, w: &mut Window, cx: &mut Cx) -> bool {
        if self.session.is_none() {
            return false;
        }
        let focused = if self.rtl_active {
            self.rtl
                .as_ref()
                .is_some_and(|v| v.read(cx).editor_focused(w, cx))
        } else {
            self.current()
                .is_some_and(|ed| ed.focus_handle(cx).is_focused(w))
        };
        if !focused {
            return false;
        }
        self.capture_rtl(cx);
        let Some((path, _)) = self.workspace_cursor(cx) else {
            return false;
        };
        if path == "board.toml" {
            return false;
        }
        match self.session.as_mut().unwrap().history(&path, redo) {
            Ok(Some((files, entry))) => {
                self.merge_shared(files, entry, if redo { "Redo" } else { "Undo" }, w, cx)
            }
            Ok(None) => {
                self.status = if redo {
                    "Nothing to redo"
                } else {
                    "Nothing to undo"
                }
                .into()
            }
            Err(error) => self.error(error),
        }
        true
    }
    fn merge_shared(
        &mut self,
        files: Files,
        entry: String,
        reason: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let (files, rtl) = Project::split_files(files);
        if rtl != self.project.rtl_buffers {
            let initial = self.project.guest && self.project.workspace_paths().next().is_none();
            let result = self.ensure_rtl(w, cx).and_then(|view| {
                view.update(cx, |r, c| r.apply_shared_sources(&rtl, w, c))?;
                self.rtl_revision = view.read(cx).shared_revision();
                Ok(())
            });
            if let Err(e) = result {
                self.stop_sharing(cx);
                self.error(e);
                return;
            }
            self.cancel_firmware(cx);
            self.project.set_rtl_buffers(rtl);
            self.update_rtl_peers(cx);
            if initial
                && files.is_empty()
                && let Some(path) = self.project.first_rtl_source().cloned()
            {
                self.open(&path, None, w, cx);
            }
            if self.project.root.is_none() && !self.project.guest {
                self.persist = Some(Instant::now() + Duration::from_millis(600));
            }
            cx.notify();
        }
        if self.project.files == files && self.project.entry == entry {
            return;
        }
        self.cancel_firmware(cx);
        // Incoming edits have the same snapshot semantics as local typing.
        self.source_changed();
        let active = self.project.active.clone();
        let removed = self
            .project
            .files
            .keys()
            .filter(|p| !files.contains_key(*p))
            .cloned()
            .collect::<Vec<_>>();
        for p in removed {
            self.project.files.remove(&p);
            self.editors.remove(&p);
            self.index.borrow_mut().remove(&p);
        }
        for (path, source) in files {
            let old = self.project.files.get(&path);
            if old == Some(&source) {
                continue;
            }
            let selection = self.editors.get(&path).zip(old).map(|(ed, old)| {
                let ed = ed.read(cx);
                let range = ed.selected_range();
                let span = map_selection(old, &source, range);
                (span, ed.scroll_offset())
            });
            self.put(path.clone(), source, w, cx);
            if let (Some(ed), Some((range, scroll))) = (self.editors.get(&path), selection) {
                ed.update(cx, |ed, cx| {
                    ed.set_selected_range(range, cx);
                    ed.set_scroll_offset(scroll, cx);
                });
            }
        }
        self.project.entry = entry;
        self.project.normalize();
        self.record_history(reason);
        if self.project.active != active && !self.rtl_active {
            self.open(&self.project.active.clone(), None, w, cx);
        }
        if !self.project.guest && self.project.root.is_none() {
            self.persist = Some(Instant::now() + Duration::from_millis(600));
        }
        if !self.debugging() {
            self.status = "Shared edits received".into();
        }
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn guest_follows_rtl_and_keeps_mixed_edits_across_mode_switches(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, c| {
        Ide::with_project(
            Project {
                guest: true,
                ..Default::default()
            },
            "Ready".into(),
            w,
            c,
        )
    });
    let path = "rtl/core.sv";
    let draft = "// 😀\nmodule core; endmodule";
    let files = Files::from([
        (path.into(), draft.into()),
        ("main.mbr".into(), "fn main() {}".into()),
        ("rtl/rom.mem".into(), "00".into()),
    ]);
    cx.update(|w, c| {
        ide.update(c, |s, c| {
            s.merge_shared(files.clone(), "main.mbr".into(), "Shared edit", w, c);
            assert!(!s.rtl_active);
            assert_eq!(s.workspace_sources(c), files);
            s.follow_peer(path, 5, w, c);
            assert!(s.rtl_active);
            assert_eq!(s.workspace_cursor(c), Some((path.to_owned(), 5)));
            assert_eq!(s.project.entry, "main.mbr");
        })
    });
    cx.simulate_input(" local");
    cx.run_until_parked();
    cx.update(|w, c| {
        ide.update(c, |s, c| {
            let mut changed = s.workspace_sources(c);
            assert!(changed[path].starts_with("// 😀 local"));
            assert_eq!(s.project.rtl_buffers[path], changed[path]);
            changed.insert("main.mbr".into(), "// remote\nfn main() {}".into());
            s.merge_shared(changed.clone(), "main.mbr".into(), "Shared edit", w, c);
            assert!(s.rtl_active);
            assert_eq!(s.workspace_sources(c), changed);
            s.follow_peer("main.mbr", 3, w, c);
            assert!(!s.rtl_active);
            assert_eq!(s.workspace_cursor(c), Some(("main.mbr".into(), 3)));
            s.open_hdl("rtl/unit.v", true, None, w, c).unwrap();
            assert_eq!(s.workspace_cursor(c).unwrap().0, "rtl/unit.v");
            assert!(
                s.workspace_snapshot(c)
                    .unwrap()
                    .rtl_buffers
                    .contains_key("rtl/unit.v")
            );
            assert!(s.project.root.is_none());
        })
    });
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn rtl_only_guest_opens_source_and_avoids_cpu_rebuilds(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, c| {
        Ide::with_project(
            Project {
                guest: true,
                ..Default::default()
            },
            "Ready".into(),
            w,
            c,
        )
    });
    cx.update(|w, c| {
        ide.update(c, |s, c| {
            let path = "ip/alu.sv";
            s.changed = false;
            for text in ["module alu; endmodule", "module alu; /* peer */ endmodule"] {
                s.merge_shared(
                    Files::from([(path.into(), text.into()), ("boot.mem".into(), "ff".into())]),
                    "".into(),
                    "Shared edit",
                    w,
                    c,
                );
                assert!(s.rtl_active);
                assert!(s.project.entry.is_empty());
                assert_eq!(s.workspace_cursor(c).unwrap().0, path);
                assert_eq!(s.workspace_sources(c)[path], text);
                assert!(!s.changed && s.pending.is_none());
            }
            assert!(s.switchable(c).is_err());
        })
    });
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn one_session_tracks_software_and_rtl_and_routes_undo(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    let path = "top.sv";
    let initial = "module top; endmodule";
    std::fs::write(folder.path().join(path), initial).unwrap();
    std::fs::write(folder.path().join("main.mbr"), "fn main() {}").unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, c)
    });
    cx.update(|w, c| {
        ide.update(c, |s, c| {
            s.open(path, None, w, c);
            let sources = s.workspace_sources(c);
            s.project
                .set_rtl_buffers(Project::split_files(sources.clone()).1);
            s.session = Some(share::Session::offline(&sources, "main.mbr"));
            s.rtl
                .as_ref()
                .unwrap()
                .update(c, |r, c| r.set_sharing(true, c));
        })
    });
    cx.simulate_input("// local\n");
    cx.run_until_parked();
    cx.read(|c| {
        let s = ide.read(c);
        let (files, entry) = s.session.as_ref().unwrap().test_snapshot();
        assert_eq!(entry, "main.mbr");
        assert!(files[path].contains("local"));
        assert_eq!(files, s.workspace_sources(c));
    });
    cx.simulate_keystrokes("ctrl-z");
    cx.run_until_parked();
    cx.read(|c| {
        let s = ide.read(c);
        assert_eq!(s.workspace_sources(c)[path], initial);
        assert_eq!(s.session.as_ref().unwrap().test_snapshot().0[path], initial);
    });
    cx.simulate_keystrokes("ctrl-shift-z ctrl-tab");
    cx.simulate_input("// software\n");
    cx.run_until_parked();
    cx.read(|c| {
        let s = ide.read(c);
        let (files, entry) = s.session.as_ref().unwrap().test_snapshot();
        assert_eq!(files, s.workspace_sources(c));
        assert_eq!(entry, "main.mbr");
        assert!(files[path].contains("local") && files["main.mbr"].contains("software"));
        assert_eq!(
            std::fs::read_to_string(folder.path().join(path)).unwrap(),
            initial
        );
    });
}
