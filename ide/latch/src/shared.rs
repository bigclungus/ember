//! Bridge the host's shared document set to Latch's live buffers. The host
//! owns transport, collaborative undo and persistence for rootless sessions.
use super::*;
use anyhow::{Result, ensure};

pub struct NewSource(pub String);
pub struct SaveWorkspace;
pub struct SharedHistory(pub bool);
pub struct ShowDock;
impl EventEmitter<NewSource> for Latch {}
impl EventEmitter<SaveWorkspace> for Latch {}
impl EventEmitter<SharedHistory> for Latch {}
impl EventEmitter<ShowDock> for Latch {}

impl Latch {
    pub fn is_shared_guest(&self) -> bool {
        self.memory_only
    }

    pub fn shared_revision(&self) -> u64 {
        self.revision
    }

    /// Remote and agent edits must not launch native tools, even if a previous
    /// local edit already scheduled a run for the next idle period.
    pub fn disable_auto(&mut self) {
        self.tests.stop_auto();
        self.fpga.stop_auto();
    }

    pub fn set_sharing(&mut self, enabled: bool, c: &mut Context<Self>) {
        if self.sharing == enabled {
            return;
        }
        self.sharing = enabled;
        if enabled {
            self.disable_auto();
        } else {
            self.set_peer_cursors(&[], c);
        }
        c.notify();
    }

    pub fn set_share_open(&mut self, open: bool, c: &mut Context<Self>) {
        if self.share_open != open {
            self.share_open = open;
            c.notify();
        }
    }

    pub(super) fn show_dock(&mut self, c: &mut Context<Self>) {
        if std::mem::take(&mut self.share_open) {
            c.emit(ShowDock);
        }
        self.dock = true;
    }

    pub fn editor_focused(&self, w: &Window, c: &App) -> bool {
        self.tabs.contains(&self.active)
            && self
                .docs
                .get(self.active)
                .is_some_and(|d| d.editor.focus_handle(c).is_focused(w))
    }

    pub fn active_cursor(&self, c: &App) -> Option<(String, usize)> {
        if !self.tabs.contains(&self.active) {
            return None;
        }
        let doc = self.docs.get(self.active)?;
        let path = doc
            .path
            .strip_prefix(&self.root)
            .ok()?
            .to_str()?
            .replace(std::path::MAIN_SEPARATOR, "/");
        Some((path, doc.editor.read(c).cursor_utf16()))
    }

    pub fn jump_to_cursor(&mut self, offset: usize, w: &mut Window, c: &mut Context<Self>) {
        if let Some(doc) = self.docs.get(self.active) {
            doc.editor.update(c, |e, c| e.goto_utf16(offset, w, c));
        }
    }

    pub fn set_peer_cursors(&mut self, peers: &[(String, String, usize)], c: &mut Context<Self>) {
        for doc in &self.docs {
            let Ok(relative) = doc.path.strip_prefix(&self.root) else {
                continue;
            };
            let marks = peers
                .iter()
                .filter(|(path, _, _)| Path::new(path) == relative)
                .map(|(_, name, offset)| (name.clone(), *offset))
                .collect();
            doc.editor.update(c, |e, c| e.set_peers(marks, c));
        }
    }

    /// Validate the complete snapshot first. Keep existing editor identities
    /// and tab order. Only an explicit save may touch host disk, and removal
    /// from the shared view never deletes a host file.
    pub fn apply_shared_sources(
        &mut self,
        files: &BTreeMap<String, String>,
        w: &mut Window,
        c: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            self.memory_only || self.root.is_absolute(),
            "No local RTL project"
        );
        let mut incoming = BTreeMap::new();
        for (name, source) in files {
            if !project::allowed(Path::new(name)) {
                continue;
            }
            ensure!(
                name.split('/').count() <= 9
                    && name.split('/').all(|part| {
                        !part.is_empty()
                            && !part.starts_with('.')
                            && !part.contains(['\\', ':'])
                            && !part.chars().any(char::is_control)
                            && !matches!(
                                part,
                                "obj_dir" | "dist" | "build" | "target" | "node_modules"
                            )
                    }),
                "Invalid shared RTL path {name}"
            );
            ensure!(
                source.len() <= 4 * 1024 * 1024,
                "Shared RTL file exceeds 4 MB: {name}"
            );
            incoming.insert(self.root.join(name), source.as_str());
        }
        let loaded: HashSet<_> = self.docs.iter().map(|d| &d.path).collect();
        let external = loaded.iter().filter(|p| !p.starts_with(&self.root)).count();
        ensure!(
            incoming.len() + external <= 300,
            "RTL projects support up to 300 files"
        );
        let mut additions = incoming.keys().filter(|p| !loaded.contains(p));
        let mut removals = self
            .docs
            .iter()
            .filter(|d| d.path.starts_with(&self.root) && !incoming.contains_key(&d.path));
        // The workspace CRDT preserves identity for one unambiguous rename.
        let rename = match (
            removals.next(),
            additions.next(),
            removals.next(),
            additions.next(),
        ) {
            (Some(doc), Some(path), None, None)
                if doc.editor.read(c).source() == incoming[path] =>
            {
                Some((doc.path.clone(), path.clone()))
            }
            _ => None,
        };

        let focused = self.editor_focused(w, c);
        let mut changed = false;
        let mut indices = vec![None; self.docs.len()];
        let mut docs = Vec::with_capacity(incoming.len() + external);
        for (index, mut doc) in std::mem::take(&mut self.docs).into_iter().enumerate() {
            if let Some((old, new)) = &rename
                && doc.path == *old
            {
                doc.path = new.clone();
                doc.new_file = !self.memory_only;
                doc.dirty = doc.new_file;
                changed = true;
            }
            if let Some(text) = incoming.remove(&doc.path) {
                if doc.editor.read(c).source() != text {
                    doc.editor.update(c, |e, c| e.apply_remote(text, c));
                    if self.memory_only {
                        doc.saved = text.to_owned();
                    }
                    doc.dirty = doc.new_file || doc.saved != text;
                    doc.lines = sim::module_lines(text);
                    doc.modules = doc.lines.iter().map(|a| a.0.clone()).collect();
                    changed = true;
                }
            } else if doc.path.starts_with(&self.root) {
                changed = true;
                continue;
            }
            indices[index] = Some(docs.len());
            docs.push(doc);
        }
        for (path, text) in incoming {
            let mut doc = self.doc(path, text.to_owned(), vec![], w, c);
            doc.new_file = !self.memory_only;
            doc.dirty = doc.new_file;
            docs.push(doc);
            changed = true;
        }
        self.docs = docs;
        if !changed {
            return Ok(());
        }
        let remap = |i: usize| indices.get(i).copied().flatten();
        let had_tab = !self.tabs.is_empty();
        let lost_active = remap(self.active).is_none();
        self.tabs = self.tabs.iter().copied().filter_map(remap).collect();
        for stack in [&mut self.back_stack, &mut self.forward_stack] {
            stack.retain_mut(|(i, _, _)| {
                if let Some(next) = remap(*i) {
                    *i = next;
                    true
                } else {
                    false
                }
            });
        }
        let mut modules = self.docs.iter().flat_map(|d| &d.modules);
        if !modules.clone().any(|m| m == &self.top) {
            self.top = modules
                .clone()
                .find(|m| *m == "top")
                .or_else(|| modules.next())
                .cloned()
                .unwrap_or_default();
        }
        self.active = remap(self.active)
            .or_else(|| self.tabs.last().copied())
            .or_else(|| self.docs.iter().position(|d| d.modules.contains(&self.top)))
            .unwrap_or(0);
        if had_tab && self.tabs.is_empty() && !self.docs.is_empty() {
            self.tabs.push(self.active);
        }
        if self
            .tests
            .selected
            .as_ref()
            .is_some_and(|m| !self.docs.iter().any(|d| d.modules.contains(m)))
        {
            self.tests.selected = None;
        }
        self.stale = true;
        self.pristine = false;
        self.pause();
        self.paused_at = None;
        self.revision += 1;
        self.diagnostics.clear();
        for doc in &self.docs {
            doc.editor.update(c, |e, c| e.set_diagnostics(vec![], c));
        }
        if !self.docs.is_empty() {
            self.sync_symbols(self.active, c);
            self.sync_editor(c);
            if focused && lost_active {
                self.focus(w, c);
            }
        }
        self.disable_auto();
        self.source_changed(w, c);
        if !self.memory_only {
            w.set_window_edited(self.dirty());
        }
        c.notify();
        Ok(())
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests;
