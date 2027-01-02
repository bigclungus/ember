//! The window, workspace commands and combined tab strip belong to Ember.
//! The HDL editor, tools, board session and trace survive a context switch.
use super::*;
use anyhow::{Result, ensure};

pub struct Tab {
    pub index: usize,
    pub path: String,
    pub dirty: bool,
    pub active: bool,
}
impl Latch {
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn dirty(&self) -> bool {
        self.docs.iter().any(|d| d.dirty)
    }
    pub fn playing(&self) -> bool {
        self.playing
    }
    pub fn looped(&self) -> bool {
        self.looped
    }
    pub fn modal_open(&self) -> bool {
        self.modal.is_some()
    }
    pub fn panels(&self) -> (bool, bool) {
        (
            self.right && !self.zoomed,
            self.dock && !self.zoomed && !self.share_open,
        )
    }
    pub fn active_index(&self) -> usize {
        self.active
    }
    pub fn search_sources(&self, c: &App) -> BTreeMap<String, String> {
        self.docs
            .iter()
            .filter_map(|d| {
                let name = d
                    .path
                    .strip_prefix(&self.root)
                    .ok()?
                    .to_str()?
                    .replace(std::path::MAIN_SEPARATOR, "/");
                Some((name, d.editor.read(c).text(c)))
            })
            .collect()
    }
    pub fn source_text(&self, path: &Path, c: &App) -> Option<String> {
        self.docs
            .iter()
            .find(|d| d.path == path)
            .map(|d| d.editor.read(c).text(c))
    }

    /// Commit a checked edit before touching the live buffer. An external
    /// disk change or a newer keystroke must leave both copies intact.
    pub fn apply_workspace_edit(
        &mut self,
        path: &Path,
        before: &str,
        range: std::ops::Range<usize>,
        replacement: &str,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(!self.memory_only, "This workspace has no local RTL folder");
        self.disable_auto();
        let d = self
            .docs
            .iter_mut()
            .find(|d| d.path == path)
            .ok_or_else(|| anyhow::anyhow!("RTL document is no longer open"))?;
        ensure!(
            d.editor.read(c).text(c) == before && before.get(range.clone()).is_some(),
            "RTL document changed"
        );
        let mut next = before.to_owned();
        next.replace_range(range.clone(), replacement);
        d.store(&self.root, &next)?;
        d.saved = next;
        d.dirty = false;
        d.editor
            .update(c, |ed, c| ed.replace(range, replacement, c));
        c.notify();
        Ok(())
    }

    pub fn remember(&self) {
        if !self.source.as_os_str().is_empty() {
            let _ = self.session().write();
        }
    }
    pub fn dirty_path(&self, path: &Path) -> bool {
        self.docs.iter().any(|d| d.path == path && d.dirty)
    }
    fn describe_document(&self, index: usize, doc: &Document) -> Tab {
        Tab {
            index,
            path: doc
                .path
                .strip_prefix(&self.root)
                .unwrap_or(&doc.path)
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/"),
            dirty: doc.dirty,
            active: index == self.active,
        }
    }
    /// All sources in the loaded design, including files without an open tab.
    pub fn documents(&self) -> impl Iterator<Item = Tab> + '_ {
        self.docs
            .iter()
            .enumerate()
            .map(|(i, doc)| self.describe_document(i, doc))
    }
    pub fn tabs(&self) -> impl Iterator<Item = Tab> + '_ {
        self.tabs
            .iter()
            .filter_map(|&i| self.docs.get(i).map(|doc| self.describe_document(i, doc)))
    }
    pub fn close_document(&mut self, index: usize, w: &mut Window, c: &mut Context<Self>) {
        // The underlying editor still participates in Save All and the quit guard.
        self.tabs.retain(|i| *i != index);
        if self.active == index {
            if let Some(&next) = self.tabs.last() {
                self.activate(next, None, w, c)
            }
        }
        c.notify();
    }
    pub fn suspend(&mut self, w: &mut Window, c: &App) {
        self.suspended = true;
        self.lab.clear_preview(w, c);
        self.remember();
    }
    pub fn resume(&mut self, w: &mut Window, c: &mut Context<Self>) {
        if std::mem::take(&mut self.suspended) && self.tab == DockTab::Lab && self.dock {
            self.start_lab(w, c);
        }
        if self.tabs.is_empty() && !self.docs.is_empty() {
            self.activate(self.active, None, w, c)
        } else {
            self.focus(w, c)
        }
    }
    pub fn select_path(
        &mut self,
        root: &Path,
        path: &Path,
        line: Option<usize>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(root == self.root, "Open the matching RTL workspace first");
        let i = if let Some(i) = self.docs.iter().position(|d| d.path == path) {
            i
        } else {
            ensure!(
                !self.memory_only
                    && !self.sharing
                    && path.starts_with(root)
                    && path.canonicalize()? == path
                    && project::allowed(path)
                    && self.docs.len() < 300,
                "Cannot open this RTL source"
            );
            let saved = project::load(path)?;
            let d = self.doc(path.to_owned(), saved, vec![], w, c);
            self.docs.push(d);
            self.revision += 1;
            self.stale = true;
            self.source_changed(w, c);
            self.docs.len() - 1
        };
        self.activate(i, line, w, c);
        Ok(())
    }
    pub fn create_source(
        &mut self,
        path: PathBuf,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.memory_only && path.starts_with(&self.root) && self.docs.len() < 300,
            "Choose a file inside the current RTL project"
        );
        let op = if project::is_source(&path)
            && path
                .file_stem()
                .is_some_and(|s| s.to_string_lossy().starts_with("tb_"))
        {
            Op::NewBench
        } else {
            Op::NewFile
        };
        self.write_output(op, path, w, c)
    }
    pub fn reload_project(
        &mut self,
        root: PathBuf,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            !self.dirty(),
            "Save your RTL edits before reloading the design"
        );
        let session = self.session();
        self.open(root, Some(&session), w, c)
    }
}
