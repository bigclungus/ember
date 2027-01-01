//! Project files are keyed by workspace-relative paths across both editors.
//! A snapshot contains current text, including unsaved drafts. Never include
//! standalone examples, generated buffers or external references implicitly.
use super::*;
impl Ide {
    pub(crate) fn workspace_sources(&self, cx: &App) -> Files {
        let mut files = self.project.files.clone();
        files.extend(self.workspace_hdl(cx));
        files
    }

    pub(crate) fn workspace_snapshot(&self, cx: &App) -> Result<Project> {
        let mut p = Project {
            name: self.project.name.clone(),
            entry: self.project.entry.clone(),
            active: self.project.active.clone(),
            breaks: self.project.breaks.clone(),
            files: self.project.files.clone(),
            dirs: self.project.dirs.clone(),
            ..Default::default()
        };
        p.set_rtl_buffers(self.workspace_hdl(cx));
        if let Some(path) = self.project.rtl_files.difference(&p.rtl_files).next() {
            anyhow::bail!(
                "Could not read {path}. Check the file or workspace size and refresh the folder."
            );
        }
        p.checked_dirs(None, None)?;
        Ok(p)
    }

    fn workspace_hdl(&self, cx: &App) -> Files {
        let mut files = self
            .rtl
            .as_ref()
            .map(|v| v.read(cx))
            .filter(|v| v.is_shared_guest() || self.project.root.as_deref() == Some(v.root()))
            .map(|v| v.search_sources(cx))
            .unwrap_or_default();
        files.retain(|p, _| self.project.rtl_files.contains(p));
        // Read unopened sources lazily. Do not read anything from disk on
        // behalf of a remote path, even if its editor is temporarily closed.
        let mut budget = 16 * 1024 * 1024;
        for p in &self.project.rtl_files {
            if files.contains_key(p) {
                continue;
            }
            if let Some(text) = self.project.rtl_buffers.get(p) {
                files.insert(p.clone(), text.clone());
            } else if let Some(root) = &self.project.root
                && self.session.is_none()
                && let Ok(file) = project::destination(root, p, false)
                && let Ok(meta) = file.symlink_metadata()
                && meta.is_file()
                && meta.len() <= budget.min(4 * 1024 * 1024)
                && let Ok(source) = std::fs::read_to_string(file)
            {
                budget -= meta.len();
                files.insert(p.clone(), source);
            }
        }
        files
    }

    /// The IDE owns file membership and the backing text for memory workspaces.
    /// GPUI observers only publish actual text changes, never cursor movement.
    pub(crate) fn capture_rtl(&mut self, cx: &mut Cx) {
        let Some(view) = self.rtl.as_ref().map(|v| v.read(cx)) else {
            return;
        };
        if self.rtl_revision == view.shared_revision() {
            return;
        }
        self.rtl_revision = view.shared_revision();
        if !view.is_shared_guest() && self.project.root.as_deref() != Some(view.root()) {
            return;
        }
        if self.session.is_none() && !view.is_shared_guest() {
            self.project.rtl_files.extend(
                view.documents()
                    .map(|tab| tab.path)
                    .filter(|p| project::valid_rtl(p)),
            );
            return;
        }
        let files = view.search_sources(cx);
        if self.project.rtl_buffers == files {
            return;
        }
        self.project.set_rtl_buffers(files);
        self.cancel_firmware(cx);
        self.sync_shared(cx);
        if self.project.root.is_none() && !self.project.guest {
            self.persist = Some(Instant::now() + Duration::from_millis(600));
        }
    }

    pub(crate) fn write_memory_rtl(
        &mut self,
        path: &str,
        source: String,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(
            self.project.root.is_none() && project::valid_rtl(path),
            "Invalid workspace path"
        );
        let mut files = self.project.rtl_buffers.clone();
        files.insert(path.into(), source);
        let mut snapshot = self.project.files.clone();
        snapshot.extend(files.clone());
        share::validate(&snapshot)?;
        if self
            .rtl
            .as_ref()
            .is_some_and(|v| !v.read(cx).is_shared_guest())
        {
            self.switchable_rtl(cx)?;
            self.leave_rtl(w, cx);
            self.rtl = None;
        }
        if let Some(r) = &self.rtl {
            r.update(cx, |r, c| r.apply_shared_sources(&files, w, c))?;
            self.rtl_revision = r.read(cx).shared_revision();
        }
        self.project.set_rtl_buffers(files);
        self.sync_shared(cx);
        self.project.autosave()?;
        cx.notify();
        Ok(())
    }
}
