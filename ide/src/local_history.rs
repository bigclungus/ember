//! Local history stays outside project files, exports and collaboration traffic.
use super::*;
use history::History;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Default)]
pub(super) struct Store {
    path: Option<PathBuf>,
    dirty: bool,
}

// The root from Project::open is canonical. Names alone would mix up folders
// with the same basename, or collide with a saved workspace of that name.
fn file_name(project: &Project) -> Option<String> {
    if project.guest {
        return None;
    }
    let mut id = Sha256::new();
    if let Some(root) = &project.root {
        id.update(b"folder\0");
        id.update(root.as_os_str().as_encoded_bytes());
    } else {
        id.update(b"workspace\0");
        id.update(project.name.as_bytes());
    }
    Some(format!("{}.json", hex::encode(id.finalize())))
}

fn write_history(path: &Path, history: &History) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("Missing history folder"))?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(history.encode().as_bytes())?;
    tmp.persist(path)?;
    Ok(())
}

impl Ide {
    pub(super) fn load_history(&mut self) {
        self.history_store = Store::default();
        self.history = History::default();
        if !cfg!(test)
            && let Some(name) = file_name(&self.project)
        {
            let loaded = (|| -> Result<()> {
                let dirs = directories::ProjectDirs::from("us", "Clungus", "Ember")
                    .ok_or_else(|| anyhow!("No app data directory"))?;
                let path = dirs.data_local_dir().join("history").join(name);
                match fs::read_to_string(&path) {
                    Ok(json) => self.history = History::decode(&json),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.into()),
                }
                self.history_store.path = Some(path);
                Ok(())
            })();
            if loaded.is_err() {
                // Leave an unreadable history untouched.
                self.history.warning = "Could not load history. New edits stay in memory.".into();
            }
        }
        self.record_history("Disk");
    }

    pub(super) fn record_history(&mut self, reason: &str) {
        if self.history.record(&self.project.files, reason) && self.history_store.path.is_some() {
            // Record every change immediately. Only debounce writing the archive.
            self.history_store.dirty = true;
            self.persist = Some(Instant::now() + Duration::from_millis(600));
        }
    }

    pub(super) fn flush_history(&mut self) {
        if self.history_store.dirty
            && let Some(path) = &self.history_store.path
        {
            if write_history(path, &self.history).is_ok() {
                self.history_store.dirty = false;
                self.history.warning.clear();
            } else {
                self.history.warning = "Could not save history. New edits stay in memory.".into();
            }
        }
    }

    pub(crate) fn restore_revision(
        &mut self,
        path: &str,
        text: String,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        self.history.close();
        if let Err(e) = self.apply_revision(path, text, w, cx) {
            self.error(e);
            self.focus_editor(w, cx);
        }
        cx.notify();
    }

    fn apply_revision(
        &mut self,
        path: &str,
        text: String,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(project::valid(path), "Cannot restore this file");
        if self.session.is_some() {
            let mut files = self.project.files.clone();
            files.insert(path.into(), text.clone());
            share::validate(&files)?;
        }
        let created = !self.project.files.contains_key(path);
        if let Some(old) = self.project.files.get(path) {
            if let Some(ed) = self.editors.get(path) {
                ensure!(
                    ed.read(cx).value().to_string() == *old,
                    "The editor has newer changes. Reopen local history."
                );
            }
        } else {
            // Restore into a new, unsaved buffer. Save will recheck disk and
            // use atomic no-clobber creation if this is a local folder.
            self.project.validate_new_file(path)?;
            self.project.dirs = self.project.checked_dirs(Some(path), None)?;
            self.project.files.insert(path.into(), String::new());
        }
        self.open(path, None, w, cx);
        let old = &self.project.files[path];
        if old != &text {
            let (start, end, suffix) = selection::changed_span(old, &text);
            let replacement = text[start..text.len() - suffix].to_owned();
            self.editors[path].update(cx, |ed, cx| {
                ed.begin_undo_group();
                ed.set_selected_range(start..end, cx);
                ed.replace(replacement, w, cx);
                ed.end_undo_group();
            });
            self.project.files.insert(path.into(), text);
        }
        if created {
            if path == project::WORKSPACE {
                self.project.entry = project::primary(&self.project.files);
            }
            self.project.normalize();
        }
        // A restore can open a different file from the last presence poll.
        // Session::sync chooses the undo scope from that cursor.
        if let Some(session) = &mut self.session {
            let ed = self.editors[path].read(cx);
            session.presence(path, ed.text().offset_to_offset_utf16(ed.cursor()));
        }
        self.pending_symbols.insert(path.into());
        self.modified_by("Restore", cx);
        self.breakpoints(cx);
        self.status = format!("Restored {path}");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_folder_and_named_histories_stay_local() -> Result<()> {
        let mut project = Project::from_files(
            "sandbox",
            Files::from([("main.mbr".into(), "before".into())]),
        );
        let folder = tempfile::tempdir()?;
        let named = file_name(&project).unwrap();
        project.root = Some(folder.path().join("one/sandbox"));
        let first = file_name(&project).unwrap();
        project.root = Some(folder.path().join("two/sandbox"));
        assert_ne!(first, file_name(&project).unwrap());
        assert_ne!(first, named);
        project.guest = true;
        assert!(file_name(&project).is_none());

        let path = folder.path().join("history").join(first);
        let mut history = History::default();
        history.record(&project.files, "Disk");
        project.files.insert("main.mbr".into(), "after".into());
        assert!(history.record(&project.files, "Edit"));
        write_history(&path, &history)?;
        let mut reopened = History::decode(&fs::read_to_string(&path)?);
        assert!(!reopened.record(&project.files, "Disk"));
        project.files.insert("main.mbr".into(), "external".into());
        assert!(reopened.record(&project.files, "Disk"));
        write_history(&path, &reopened)?;
        assert_eq!(fs::read_to_string(&path)?, reopened.encode());
        Ok(())
    }

    #[cfg(feature = "ui-tests")]
    #[gpui::test]
    fn restore_is_an_undoable_edit_and_never_overwrites_disk(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("main.mbr");
        fs::write(&file, "αβ").unwrap();
        let (ide, cx) = cx.add_window_view(|w, cx| {
            Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, cx)
        });
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                s.act(Action::History, w, cx);
                assert!(s.history.visible());
                s.restore_revision("main.mbr", "α😀β".into(), w, cx);
                assert!(!s.history.visible());
                assert!(s.project.dirty("main.mbr"));
                assert_eq!(s.history.files["main.mbr"].stamp.reason, "Restore");
            });
        });
        cx.read(|cx| assert_eq!(ide.read(cx).project.files["main.mbr"], "α😀β"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "αβ");
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-z"
        } else {
            "ctrl-z"
        });
        cx.read(|cx| {
            let s = ide.read(cx);
            assert_eq!(s.project.files["main.mbr"], "αβ");
            assert_eq!(s.history.files["main.mbr"].text(1).as_deref(), Some("α😀β"));
        });
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                s.restore_revision("removed.mbr", "old".into(), w, cx);
                assert_eq!(s.project.active, "removed.mbr");
                assert!(s.project.dirty("removed.mbr"));
                assert!(!folder.path().join("removed.mbr").exists());
                let conflict = folder.path().join("conflict.mbr");
                fs::write(&conflict, "outside").unwrap();
                assert!(
                    s.apply_revision("conflict.mbr", "old".into(), w, cx)
                        .is_err()
                );
                assert_eq!(fs::read_to_string(&conflict).unwrap(), "outside");
            });
        });
    }
}
