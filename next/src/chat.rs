//! Browser chat and peer presence use UTF-16 offsets in the active buffer.
//! Apply acknowledged changes on GPUI's UI thread through the editor history.
use super::*;

#[derive(Deserialize)]
pub struct Edit {
    id: u32,
    path: String,
    original: Option<String>,
    changed: String,
    start: usize,
    end: usize,
    after: String,
}

fn byte_offset(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        if units == offset {
            return Some(at);
        }
        units += c.len_utf16();
        if units > offset {
            return None;
        }
    }
    (units == offset).then_some(text.len())
}

impl Ide {
    pub fn set_chat(&mut self, show: bool, cx: &mut Cx) {
        self.chat_open = show;
        self.selection = None;
        if show {
            self.panel_expanded = false;
            self.sync_selection(cx);
        }
        host("chat", if show { "open" } else { "close" });
        cx.notify()
    }
    pub fn sync_selection(&mut self, cx: &Cx) {
        if !self.chat_open && self.share_label == "Share" {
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
        let diagnostics = self
            .errors
            .iter()
            .take(40)
            .map(|(at, m)| format!("{}:{} {m}", at.path, at.line))
            .collect::<Vec<_>>()
            .join("\n");
        host("select",&json!({"path": path, "start":offset(range.start), "end":offset(range.end), "diagnostics":diagnostics}).to_string());
        self.selection = Some((path.clone(), range));
    }

    pub fn agent_edit(&mut self, edit: Edit, w: &mut Window, cx: &mut Cx) {
        let id = edit.id;
        if host("valid", &id.to_string()) != "yes" {
            return;
        }
        let result = self.apply_edit(edit, w, cx);
        let error = result.err().map(|e| e.to_string()).unwrap_or_default();
        host("written", &json!({"id":id,"error":error}).to_string());
    }

    fn apply_edit(&mut self, edit: Edit, w: &mut Window, cx: &mut Cx) -> anyhow::Result<()> {
        let path = edit.path.strip_prefix('/').unwrap_or(&edit.path);
        ensure!(
            self.storage_error.is_empty(),
            "Fix browser storage before changing the workspace."
        );
        ensure!(
            project::valid(path)
                && path.split('/').count() <= 32
                && edit.changed.len() <= 1_000_000,
            "Invalid file path or size"
        );
        ensure!(
            self.project.files.get(path) == edit.original.as_ref(),
            "File changed while the agent was working."
        );
        let old = edit.original.as_deref().unwrap_or("");
        let start = byte_offset(old, edit.start).ok_or_else(|| anyhow!("Invalid edit start"))?;
        let end = byte_offset(old, edit.end).ok_or_else(|| anyhow!("Invalid edit end"))?;
        ensure!(
            start <= end
                && format!("{}{}{}", &old[..start], edit.after, &old[end..]) == edit.changed,
            "Invalid edit"
        );
        if edit.original.is_none() {
            self.project.dirs = self.project.checked_dirs(Some(path), None)?;
            self.project.files.insert(path.to_string(), String::new());
            self.project.normalize();
        }
        if !self.editors.contains_key(path) {
            self.open(path, None, w, cx);
        }
        let ed = self
            .editors
            .get(path)
            .ok_or_else(|| anyhow!("Editor unavailable"))?;
        ensure!(
            ed.read(cx).value().to_string() == old,
            "Newer editor changes detected."
        );
        ed.update(cx, |ed, cx| {
            ed.set_selected_range(start..end, cx);
            ed.replace(edit.after, w, cx);
        });
        let updated = ed.read(cx).value().to_string();
        ensure!(
            updated == edit.changed,
            "Could not apply the requested edit."
        );
        self.project.files.insert(path.to_string(), updated);
        self.pending_symbols.insert(path.to_string());
        self.edited_by("Assistant", cx);
        ensure!(
            self.storage_error.is_empty(),
            "Edited in memory only. Download a ZIP before reloading."
        );
        Ok(())
    }
}
