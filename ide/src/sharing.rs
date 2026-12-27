use super::*;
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
                        if let Some(session) = s.session.take() {
                            s.folders.cancel_scan();
                            session.stop();
                        }
                        s.peers.clear();
                        s.marks(cx);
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
                    |s, _, cx| {
                        match share::Session::host(&s.name, &s.project.files, &s.project.entry) {
                            Ok(session) => {
                                s.folders.cancel_scan();
                                s.session = Some(session);
                                s.share_status = "Connecting…".into();
                                s.peers.clear();
                            }
                            Err(error) => s.error(error),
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
        if self.project.guest && (!self.project.files.is_empty() || !self.project.dirs.is_empty()) {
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
            if self.project.files.contains_key(&path) {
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
                        if !s.project.files.contains_key(&path) {
                            return;
                        }
                        s.open(&path, None, w, cx);
                        if let Some(ed) = s.current() {
                            ed.update(cx, |ed, cx| {
                                let byte = ed.text().offset_utf16_to_offset(offset);
                                ed.set_cursor_position(ed.text().offset_to_position(byte), w, cx);
                            });
                        }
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

    pub(crate) fn poll_share(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.set_name(&self.name);
        let path = &self.project.active;
        if let Some(editor) = self
            .editors
            .get(path)
            .filter(|_| self.project.files.contains_key(path))
        {
            let ed = editor.read(cx);
            session.presence(path, ed.text().offset_to_offset_utf16(ed.cursor()));
        } else {
            session.presence("", 0);
        }
        for _ in 0..12 {
            let Some(event) = self.session.as_mut().and_then(share::Session::poll) else {
                break;
            };
            match event {
                share::Event::Status(status) => self.share_status = status,
                share::Event::Peers(peers) => {
                    self.peers = peers;
                    self.marks(cx);
                }
                share::Event::Ended(reason) => {
                    self.folders.cancel_scan();
                    self.session = None;
                    self.peers.clear();
                    self.share_status = reason;
                    self.panel = Panel::Share;
                    self.marks(cx);
                }
                share::Event::Project(files, entry) => self.merge_shared(files, entry, w, cx),
            }
            cx.notify();
        }
    }

    pub(crate) fn shared_history(&mut self, redo: bool, w: &mut Window, cx: &mut Cx) -> bool {
        if !self
            .current()
            .is_some_and(|ed| ed.focus_handle(cx).is_focused(w))
            || self.project.active == "board.toml"
        {
            return false;
        }
        let Some(session) = &mut self.session else {
            return false;
        };
        match session.history(&self.project.active, redo) {
            Ok(Some((files, entry))) => self.merge_shared(files, entry, w, cx),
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
    fn merge_shared(&mut self, files: Files, entry: String, w: &mut Window, cx: &mut Cx) {
        if self.project.files == files && self.project.entry == entry {
            return;
        }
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
        if self.project.active != active {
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

// GPUI selections are byte ranges. Keep both ends anchored to unaffected text
// when another peer inserts or deletes content above the visible selection.
pub(crate) fn map_selection(
    old: &str,
    next: &str,
    range: std::ops::Range<usize>,
) -> std::ops::Range<usize> {
    let (start, end, suffix) = share::changed_span(old, next);
    let map = |offset: usize| {
        if offset <= start {
            offset
        } else if offset >= end {
            next.len().saturating_sub(old.len().saturating_sub(offset))
        } else {
            next.len() - suffix
        }
    };
    map(range.start)..map(range.end)
}

#[cfg(test)]
mod tests {
    use super::map_selection;
    #[test]
    fn remote_edit_keeps_multibyte_selection() {
        assert_eq!(map_selection("hi 😀", "abc hi 😀", 3..7), 7..11);
        assert_eq!(map_selection("abc hi 😀", "hi 😀", 7..11), 3..7);
    }
}
