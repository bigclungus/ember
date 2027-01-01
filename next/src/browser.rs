//! Keep the running image, open buffers and local selection when another
//! participant edits a file or the Hardware pane saves its board.
use super::*;

#[derive(Deserialize)]
pub struct Peer {
    name: String,
    pub path: String,
    color: String,
    start: usize,
    pub end: usize,
}

impl Ide {
    pub fn merge_workspace(&mut self, mut p: Project, w: &mut Window, cx: &mut Cx) {
        let active = self.project.active.clone();
        p.name = "Browser".into();
        p.normalize();
        let mut software_changed = self.project.entry != p.entry;
        for path in self
            .project
            .files
            .keys()
            .filter(|p0| !p.files.contains_key(*p0))
        {
            software_changed |= !project::valid_rtl(path);
            self.editors.remove(path);
            self.index.borrow_mut().remove(path);
            self.pending_symbols.remove(path);
        }
        for (path, source) in &p.files {
            let old = self.project.files.get(path);
            if old == Some(source) {
                continue;
            }
            software_changed |= !project::valid_rtl(path);
            if let (Some(ed), Some(old)) = (self.editors.get(path), old) {
                ed.update(cx, |ed, cx| {
                    let selection = selection::map_selection(old, source, ed.selected_range());
                    let scroll = ed.scroll_offset();
                    ed.set_value(source.clone(), w, cx);
                    ed.set_selected_range(selection, cx);
                    ed.set_scroll_offset(scroll, cx);
                });
            }
            self.index.borrow_mut().add(path, source);
            self.pending_symbols.remove(path);
        }
        self.project = p;
        if self.project.active != active {
            self.open_background(&self.project.active.clone(), w, cx);
        }
        self.workspace_edited(
            if self.share_label == "Share" {
                "Hardware"
            } else {
                "Shared"
            },
            software_changed,
            cx,
        );
        self.marks(cx);
    }

    // Ask the editor for the actual laid-out character coordinates. This
    // keeps carets aligned through horizontal scrolling and non-ASCII text.
    pub fn peer_cursors(&self, cx: &Cx) -> Vec<Div> {
        let mut cursors = vec![];
        let Some(ed) = self.current() else {
            return cursors;
        };
        let ed = ed.read(cx);
        let area = ed.input_bounds();
        for p in self.peers.iter().filter(|p| p.path == self.project.active) {
            let color =
                u32::from_str_radix(p.color.trim_start_matches('#'), 16).unwrap_or(0x64d8cb);
            let end = ed.text().offset_utf16_to_offset(p.end);
            let Some(at) = ed.range_to_bounds(&(end..end)) else {
                continue;
            };
            if !area.contains(&at.origin) {
                continue;
            }
            if p.start != p.end {
                let start = ed.text().offset_utf16_to_offset(p.start);
                if let Some(left) = ed.range_to_bounds(&(start..start)) {
                    if left.origin.y == at.origin.y && area.contains(&left.origin) {
                        cursors.push(
                            div()
                                .absolute()
                                .left(left.origin.x.min(at.origin.x))
                                .top(at.origin.y)
                                .w((left.origin.x - at.origin.x).abs())
                                .h(at.size.height)
                                .bg(rgba(color << 8 | 0x38)),
                        );
                    }
                }
            }
            cursors.push(
                div()
                    .absolute()
                    .left(at.origin.x)
                    .top(at.origin.y)
                    .w(px(2.))
                    .h(at.size.height)
                    .bg(rgb(color))
                    .child(
                        div()
                            .absolute()
                            .bottom(at.size.height)
                            .left_0()
                            .px_1()
                            .text_size(px(10.))
                            .whitespace_nowrap()
                            .text_color(rgb(0x101319))
                            .bg(rgb(color))
                            .child(p.name.clone()),
                    ),
            );
        }
        cursors
    }
}
impl Ide {
    pub(crate) fn close_chat(&mut self, w: &mut Window, cx: &mut Cx) {
        self.chat_open = false;
        self.dismiss(w, cx);
    }
    pub(crate) fn chat_diagnostics(&self) -> String {
        self.errors
            .iter()
            .take(40)
            .map(|(at, m)| format!("{}:{}:{} {m}", at.path, at.line, at.col))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn sync_selection(&mut self, cx: &Cx) {
        if self.share_label == "Share" {
            return;
        }
        let path = &self.project.active;
        let range = self
            .current()
            .map(|e| e.read(cx).selected_range())
            .unwrap_or(0..0);
        if self
            .selection
            .as_ref()
            .is_some_and(|(p, r)| p == path && r == &range)
        {
            return;
        }
        let text = self
            .project
            .files
            .get(path)
            .map(String::as_str)
            .unwrap_or("");
        let offset = |i| text.get(..i).unwrap_or("").encode_utf16().count();
        host(
            "select",
            &json!({"path": path, "start":offset(range.start), "end":offset(range.end)})
                .to_string(),
        );
        self.selection = Some((path.clone(), range));
    }
}
