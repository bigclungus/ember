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
    pub fn modal_open(&self) -> bool {
        self.modal.is_some()
    }
    pub fn panels(&self) -> (bool, bool, bool) {
        (
            self.explorer && !self.zoomed,
            self.right && !self.zoomed,
            self.dock,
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
    pub fn remember(&self) {
        if !self.source.as_os_str().is_empty() {
            let _ = self.session().write();
        }
    }
    pub fn dirty_path(&self, path: &Path) -> bool {
        self.docs.iter().any(|d| d.path == path && d.dirty)
    }
    pub fn tabs(&self) -> impl Iterator<Item = Tab> + '_ {
        self.tabs.iter().copied().filter_map(|index| {
            let doc = self.docs.get(index)?;
            Some(Tab {
                index,
                path: doc
                    .path
                    .strip_prefix(&self.root)
                    .unwrap_or(&doc.path)
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/"),
                dirty: doc.dirty,
                active: index == self.active,
            })
        })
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
                path.starts_with(root)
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
            path.starts_with(&self.root) && self.docs.len() < 300,
            "Choose a file inside the current RTL project"
        );
        self.write_output(Op::NewFile, path, w, c)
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
