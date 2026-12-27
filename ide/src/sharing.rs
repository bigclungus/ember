use super::*;
use crate::ui::{button, col, row};

impl Ide {
    pub(crate) fn share_panel(&self, cx: &mut Cx) -> Div {
        let mut controls = row().items_center().flex_wrap().gap_2().child(button(
            "peer-name",
            format!("Name   {}", self.name),
            cx,
            |s, w, cx| {
                s.ask(Prompt::Name, &s.name.clone(), w, cx);
            },
        ));
        if self.session.is_some() {
            controls = controls
                .child(button("share-copy", "Copy link", cx, |s, _, cx| {
                    if let Some(session) = &s.session {
                        cx.write_to_clipboard(ClipboardItem::new_string(session.link().to_owned()));
                        s.status = "Invitation copied".into();
                        cx.notify();
                    }
                }))
                .child(button(
                    "share-stop",
                    if self.project.guest {
                        "Leave"
                    } else {
                        "Stop sharing"
                    },
                    cx,
                    |s, _, cx| {
                        if let Some(session) = s.session.take() {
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
                ));
        } else {
            if !self.project.guest {
                controls =
                    controls.child(button("share-start", "Start sharing", cx, |s, _, cx| {
                        match share::Session::host(&s.name, &s.project.files, &s.project.entry) {
                            Ok(session) => {
                                s.session = Some(session);
                                s.share_status = "Connecting…".into();
                                s.peers.clear();
                            }
                            Err(error) => s.error(error),
                        }
                        cx.notify();
                    }));
            }
            controls = controls.child(button("share-join", "Join with link", cx, |s, w, cx| {
                s.ask(Prompt::Join, "", w, cx)
            }));
        }
        if self.project.guest && !self.project.files.is_empty() {
            controls = controls.child(button("share-fork", "Fork to workspace", cx, |s, w, cx| {
                s.ask(Prompt::Fork, "", w, cx)
            }));
        }
        let mut body = col().gap_2().p_3().w_full()
            .child(controls)
            .child(div().text_color(rgb(0xa7b3c5)).child(
                if self.project.guest {
                    "Shared files stay in memory. Fork to keep a copy. Review shared TypeScript before running it."
                } else {
                    "Anyone with the link can edit every file, including unsaved changes. Local folders still require Save."
                }
            ));
        if !self.share_status.is_empty() {
            body = body.child(
                div()
                    .text_color(rgb(0x79d7c7))
                    .child(self.share_status.clone()),
            );
        }
        let mut people = row().flex_wrap().gap_2();
        for (i, peer) in self.peers.iter().enumerate() {
            let path = peer.path.clone();
            let offset = peer.offset;
            let label = if path.is_empty() {
                peer.name.clone()
            } else {
                format!("{}   ·   {}", peer.name, path)
            };
            people = people.child(button(format!("peer-{i}"), label, cx, move |s, w, cx| {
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
        body.child(people)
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
        self.invalidate(w, cx);
        self.pending = None;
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
        self.status = "Shared edits received".into();
    }
}

// GPUI selections are byte ranges. Keep both ends anchored to unaffected text
// when another peer inserts or deletes content above the visible selection.
fn map_selection(old: &str, next: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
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
