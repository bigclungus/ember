//! Explorer operations for local folders and named workspaces.
use super::*;

#[derive(Default)]
pub(super) struct FolderSync {
    pub(super) rename: Option<String>,
    setup: Option<gpui::Task<()>>,
    watcher: Option<project::watch::Watcher>,
    scan: Option<gpui::Task<()>>,
    rescan: bool,
    fallback: Option<Instant>,
    last_error: Option<String>,
    pub(super) conflicts: Vec<String>,
}

impl FolderSync {
    // The callback belongs to this folder and this sharing session only.
    pub(super) fn cancel_scan(&mut self) {
        if self.scan.take().is_some() {
            self.rescan = true;
        }
    }
}

enum Scan {
    Automatic,
    Manual,
    Reload { path: String, text: String },
}

impl Ide {
    pub(crate) fn tree_action(
        &mut self,
        op: ui::TreeAction,
        path: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        use ui::TreeAction::*;
        self.release_keyboard();
        let folder = path.ends_with('/');
        let name = path.trim_end_matches('/');
        match op {
            Open => self.act(Action::Open(path.to_owned()), w, cx),
            History => self.show_history(path, w, cx),
            Entry if self.project.files.contains_key(path) => {
                self.act(Action::Entry(path.to_owned()), w, cx)
            }
            Entry => self.error("File no longer exists"),
            New | NewFolder => {
                let parent = path.rfind('/').map_or("", |i| &path[..=i]);
                let prompt = if matches!(op, NewFolder) {
                    Prompt::NewFolder
                } else {
                    Prompt::New
                };
                self.ask(prompt, parent, w, cx);
                self.query.update(cx, |q, cx| {
                    q.set_selected_range(parent.len()..parent.len(), cx)
                });
            }
            Rename | Delete if folder && self.session.is_some() => {
                self.error("Stop sharing before renaming or deleting folders");
            }
            Delete if folder => self.confirm_delete_folder(name, w, cx),
            Rename | Delete => {
                if !folder {
                    if !self.project.files.contains_key(path) {
                        self.error("File no longer exists");
                        return;
                    }
                    self.open(path, None, w, cx);
                    if matches!(op, Delete) {
                        self.act(Action::Delete, w, cx);
                        return;
                    }
                }
                if folder {
                    self.folders.rename = Some(name.to_owned());
                    self.ask(Prompt::RenameFolder, name, w, cx);
                } else {
                    self.ask(Prompt::Rename, name, w, cx);
                }
                let start = name.rfind('/').map_or(0, |i| i + 1);
                self.query
                    .update(cx, |q, cx| q.set_selected_range(start..name.len(), cx));
            }
        }
    }

    fn confirm_delete_folder(&mut self, name: &str, w: &mut Window, cx: &mut Cx) {
        let detail = if self.project.root.is_some() {
            match project::trash() {
                Ok(path) => format!(
                    "Nonempty folders move to Ember trash at {}. Unlisted files block deletion.",
                    path.display()
                ),
                Err(e) => return self.error(e),
            }
        } else {
            "All files and subfolders in this folder will be removed from the workspace.".to_owned()
        };
        let choice = w.prompt(
            PromptLevel::Warning,
            &format!("Delete {name}/?"),
            Some(&detail),
            &["Cancel", "Delete"],
            cx,
        );
        let name = name.to_owned();
        let files = self.project.files.clone();
        let dirs = self.project.dirs.clone();
        let root = self.project.root.clone();
        let workspace = self.project.name.clone();
        cx.spawn_in(w, async move |this, cx| {
            if choice.await == Ok(1) {
                let _ = cx.update(|w, cx| {
                    this.update(cx, |s, cx| {
                        if s.project.root != root
                            || s.project.name != workspace
                            || s.project.files != files
                            || s.project.dirs != dirs
                        {
                            s.error("Workspace changed. Delete cancelled.");
                        } else if let Err(e) = s.edit_folder(&name, None, w, cx) {
                            s.error(e);
                        }
                        cx.notify();
                    })
                });
            }
        })
        .detach();
    }

    pub(super) fn edit_folder(
        &mut self,
        old: &str,
        new: Option<&str>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        ensure!(
            self.session.is_none(),
            "Stop sharing before renaming or deleting folders"
        );
        let prefix = format!("{old}/");
        let previous: Vec<_> = self
            .project
            .files
            .keys()
            .filter(|p| p.starts_with(&prefix))
            .cloned()
            .collect();
        let active = self.project.active.clone();
        self.project.change_folder(old, new)?;
        self.folders.cancel_scan();
        self.collapsed.retain(|p| !p.starts_with(&prefix));
        for path in previous {
            self.editors.remove(&path);
            self.pending_symbols.remove(&path);
            self.index.borrow_mut().remove(&path);
            if let Some(new) = new {
                let dest = format!("{new}{}", &path[old.len()..]);
                self.index
                    .borrow_mut()
                    .add(&dest, &self.project.files[&dest]);
            }
        }
        if active != self.project.active && !self.rtl_active {
            self.open(&self.project.active.clone(), None, w, cx);
            if self.project.active.is_empty() {
                w.set_window_title(&format!("{}   ·   Ember", self.project.name));
            }
        }
        if let Some(new) = new {
            self.history.rename(old, new);
            self.file_tree
                .reveal(&format!("{new}/"), &mut self.collapsed);
        }
        self.modified_by(if new.is_some() { "Rename" } else { "Delete" }, cx);
        self.breakpoints(cx);
        if !self.should_check_entry() {
            self.output = None;
            self.listing.update(cx, |ed, cx| ed.set_value("", w, cx));
        }
        self.status = if let Some(new) = new {
            format!("Renamed {old}/ to {new}/")
        } else {
            format!("Deleted {old}/")
        };
        Ok(())
    }

    pub(super) fn watch_folder(&mut self, w: &mut Window, cx: &mut Cx) {
        self.folders = FolderSync::default();
        let Some(root) = self.project.root.clone() else {
            return;
        };
        // Installing recursive watches may walk a large checkout. Reconcile once
        // after registration to cover the interval since the initial read.
        self.folders.setup = Some(cx.spawn_in(w, async move |this, cx| {
            let watcher = cx
                .background_executor()
                .spawn(async move { project::watch::Watcher::new(&root) })
                .await;
            let _ = this.update(cx, |s, cx| {
                match watcher {
                    Ok(watcher) => s.folders.watcher = Some(watcher),
                    Err(e) => {
                        s.folders.fallback = Some(Instant::now());
                        s.log(format!(
                            "File watcher unavailable. Checking disk periodically. {e}"
                        ));
                        cx.notify();
                    }
                }
                s.folders.rescan = true;
            });
        }));
    }

    pub(super) fn poll_folder(&mut self, now: Instant, w: &mut Window, cx: &mut Cx) {
        if self.project.root.is_none() || self.session.is_some() || self.folders.scan.is_some() {
            return;
        }
        // Avoid changing the file or board underneath an in-progress command.
        if self.prompt.is_some() || self.prefs.visible {
            return;
        }
        let due = self.folders.fallback.is_some_and(|t| now >= t);
        let changed = self
            .folders
            .watcher
            .as_mut()
            .is_some_and(|watch| watch.poll(now));
        if due || changed || self.folders.rescan {
            if due {
                self.folders.fallback = Some(now + Duration::from_secs(4));
            }
            self.scan_folder(Scan::Automatic, w, cx);
        }
    }

    pub(super) fn create_folder(&mut self, input: &str) -> Result<()> {
        let path = input.strip_suffix('/').unwrap_or(input);
        self.project.new_folder(path)?;
        // Cancel any older scan that could drop this newly created directory.
        self.folders.cancel_scan();
        if self.project.root.is_none() {
            self.persist = Some(Instant::now());
        }
        self.explorer = true;
        self.file_tree
            .reveal(&format!("{path}/"), &mut self.collapsed);
        self.status = format!("Created {path}/");
        Ok(())
    }

    pub(super) fn refresh_folder(&mut self, w: &mut Window, cx: &mut Cx) -> Result<()> {
        ensure!(self.project.root.is_some(), "Open a local folder first");
        self.scan_folder(Scan::Manual, w, cx);
        Ok(())
    }

    pub(super) fn reload_file(&mut self, w: &mut Window, cx: &mut Cx) -> Result<()> {
        ensure!(
            self.project.root.is_some() && self.session.is_none(),
            "Open an unshared local folder first"
        );
        let path = self.project.active.clone();
        let text = self
            .project
            .files
            .get(&path)
            .ok_or_else(|| anyhow!("Select a local file first"))?
            .clone();
        self.scan_folder(Scan::Reload { path, text }, w, cx);
        Ok(())
    }

    fn scan_folder(&mut self, mode: Scan, w: &mut Window, cx: &mut Cx) {
        let Some(root) = self.project.root.clone() else {
            return;
        };
        let automatic = matches!(mode, Scan::Automatic);
        let sharing = self.session.is_some();
        let confirm = match &mode {
            Scan::Manual if sharing => Some(w.prompt(
                PromptLevel::Warning,
                "Refresh shared folder?",
                Some("Disk changes will be shared with everyone in this session. Unsaved edits will be kept."),
                &["Cancel", "Refresh"],
                cx,
            )),
            Scan::Reload { path, .. } if self.project.dirty(path) => Some(w.prompt(
                PromptLevel::Warning,
                &format!("Discard edits to {path}?"),
                Some("Reload the disk copy. If the file was deleted on disk the editor will close."),
                &["Cancel", "Discard and reload"],
                cx,
            )),
            _ => None,
        };
        if !automatic {
            self.status = "Refreshing folder…".into();
        }
        self.folders.rescan = false;
        let baseline = self.project.disk.clone();
        self.folders.scan = Some(cx.spawn_in(w, async move |this, cx| {
            if let Some(answer) = confirm
                && answer.await != Ok(1)
            {
                let _ = this.update(cx, |s, cx| {
                    s.folders.scan = None;
                    s.folders.rescan = true;
                    s.status = "Refresh cancelled".into();
                    cx.notify();
                });
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move {
                    ensure!(
                        root.is_dir() && root.canonicalize()? == root,
                        "Folder location changed"
                    );
                    Project::open(&root)
                })
                .await;
            let _ = cx.update(|w, cx| {
                this.update(cx, |s, cx| {
                    s.folders.scan = None;
                    let discard = match &mode {
                        Scan::Reload { path, text } if s.project.files.get(path) == Some(text) => {
                            Some(path.as_str())
                        }
                        Scan::Reload { .. } => {
                            s.log("File edited during reload. Kept the newer edits.");
                            s.folders.rescan = true;
                            cx.notify();
                            return;
                        }
                        _ => None,
                    };
                    if s.project.disk != baseline
                        || s.session.is_some() != sharing
                        || (automatic && (s.prompt.is_some() || s.prefs.visible))
                    {
                        s.folders.rescan = true;
                        if !automatic {
                            s.log("Workspace changed during scan. Refresh again.");
                        }
                    } else if let Err(e) =
                        result.and_then(|fresh| s.apply_scan(fresh, automatic, discard, w, cx))
                    {
                        let message = format!("Could not refresh folder. {e}");
                        if !automatic {
                            s.error(&message);
                        } else if s.folders.last_error.as_ref() != Some(&message) {
                            s.log(&message);
                        }
                        s.folders.last_error = Some(message);
                        // Recover from a transient git checkout or a partially written file.
                        s.folders.fallback = Some(Instant::now() + Duration::from_secs(4));
                    } else {
                        s.folders.last_error = None;
                        if s.folders.watcher.is_some() {
                            s.folders.fallback = None;
                        }
                    }
                    cx.notify();
                })
            });
        }));
    }

    fn apply_scan(
        &mut self,
        mut fresh: Project,
        automatic: bool,
        discard: Option<&str>,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Result<()> {
        if self.session.is_some() {
            ensure!(
                !automatic && discard.is_none(),
                "Confirm a shared folder refresh first"
            );
            // Refresh can add RTL files. Retain the shared drafts, including
            // new documents that haven't been explicitly saved to disk yet.
            let root = fresh
                .root
                .as_ref()
                .ok_or_else(|| anyhow!("Workspace folder changed"))?;
            let mut sources = fresh.files.clone();
            sources.extend(self.project.rtl_buffers.clone());
            let mut bytes = sources.values().map(String::len).sum::<usize>();
            for path in fresh.rtl_files.difference(&self.project.rtl_files) {
                let file = project::destination(root, path, false)?;
                ensure!(
                    file.symlink_metadata()?.is_file() && file.metadata()?.len() <= 4 * 1024 * 1024,
                    "Invalid RTL file {path}"
                );
                let source = std::fs::read_to_string(file)?;
                bytes += source.len();
                ensure!(bytes <= 16_000_000, "Shared workspace too large");
                sources.insert(path.clone(), source);
            }
            share::validate(&sources)?;
            fresh
                .rtl_files
                .extend(self.project.rtl_files.iter().cloned());
        } else if let Some(view) = &self.rtl
            && fresh.root.as_deref() == Some(view.read(cx).root())
        {
            // A newly shared file may not be on disk when the host stops
            // sharing. Keep its unsaved buffer visible until the host saves.
            fresh.rtl_files.extend(
                view.read(cx)
                    .documents()
                    .filter(|doc| doc.dirty && project::valid_rtl(&doc.path))
                    .map(|doc| doc.path),
            );
        }
        let active = self.project.active.clone();
        let focus = w.focused(cx).filter(|_| {
            !self
                .current()
                .is_some_and(|ed| ed.focus_handle(cx).is_focused(w))
        });
        let changes = self.project.refresh(fresh, discard)?;
        for path in &changes.removed {
            self.editors.remove(path);
            self.pending_symbols.remove(path);
            self.index.borrow_mut().remove(path);
        }
        for path in changes.added.iter().chain(&changes.updated) {
            let text = &self.project.files[path];
            if let Some(ed) = self.editors.get(path) {
                ed.update(cx, |ed, cx| {
                    let range = sharing::map_selection(&ed.value(), text, ed.selected_range());
                    let scroll = ed.scroll_offset();
                    ed.set_value(text.clone(), w, cx);
                    ed.set_selected_range(range, cx);
                    ed.set_scroll_offset(scroll, cx);
                });
            }
            self.index.borrow_mut().add(path, text);
            self.pending_symbols.remove(path);
        }
        if active != self.project.active && !self.rtl_active {
            self.open(&self.project.active.clone(), None, w, cx);
            if let Some(handle) = focus {
                handle.focus(w, cx);
            }
            if self.project.active.is_empty() {
                w.set_window_title(&format!("{}   ·   Ember", self.project.name));
            }
        }
        if !(changes.added.is_empty() && changes.updated.is_empty() && changes.removed.is_empty()) {
            self.modified_by("Disk", cx);
            self.breakpoints(cx);
            if !self.should_check_entry() {
                self.output = None;
                self.listing.update(cx, |ed, cx| ed.set_value("", w, cx));
            }
        }
        if !changes.conflicts.is_empty()
            && (!automatic || changes.conflicts != self.folders.conflicts)
        {
            let message = format!(
                "Kept unsaved edits to files changed on disk. Export your edits before choosing Reload active file from disk.\n{}",
                changes.conflicts.join("\n")
            );
            if automatic {
                self.log(message);
            } else {
                self.error(message);
            }
        }
        self.folders.conflicts = changes.conflicts;
        let rtl_added = if let Some(view) = &self.rtl
            && Some(view.read(cx).root()) == self.project.root.as_deref()
        {
            view.update(cx, |rtl, cx| {
                rtl.add_workspace_sources(&self.project.rtl_files, w, cx)
            })?
        } else {
            0
        };
        if !automatic {
            self.log(format!(
                "Folder refreshed · {} added · {} updated · {} removed",
                changes.added.len() + rtl_added,
                changes.updated.len(),
                changes.removed.len()
            ));
        }
        Ok(())
    }
}

#[cfg(all(test, feature = "ui-tests"))]
mod tests {
    use super::*;
    use std::fs;

    #[gpui::test]
    fn refresh_enrolls_rtl_sources_without_replacing_the_live_editor(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        fs::write(root.join("main.mbr"), "fn main() {}").unwrap();
        fs::write(root.join("top.sv"), "module top; endmodule\n").unwrap();
        let (ide, cx) = cx.add_window_view(|w, cx| {
            Ide::with_project(Project::open(root).unwrap(), "Ready".into(), w, cx)
        });
        cx.update(|w, cx| ide.update(cx, |s, cx| s.open("top.sv", None, w, cx)));
        cx.simulate_input("// draft");
        fs::remove_file(root.join("main.mbr")).unwrap();
        fs::write(root.join("lib.mbr"), "fn helper() {}").unwrap();
        fs::create_dir(root.join("rtl")).unwrap();
        fs::write(root.join("rtl/uart.v"), "module uart; endmodule\n").unwrap();
        cx.update(|w, cx| {
            ide.update(cx, |s, cx| {
                let focus = w.focused(cx).unwrap();
                for _ in 0..2 {
                    s.apply_scan(Project::open(root).unwrap(), true, None, w, cx)
                        .unwrap();
                }
                assert!(s.rtl_active && focus.is_focused(w));
                assert_eq!(s.project.active, "lib.mbr");
                assert!(s.project.rtl_files.contains("rtl/uart.v"));
                let rtl = s.rtl.as_ref().unwrap().read(cx);
                assert_eq!(rtl.documents().count(), 2);
                assert_eq!(rtl.tabs().count(), 1);
                let top = rtl.tabs().next().unwrap();
                assert!(top.active && top.dirty && top.path == "top.sv");
                let buffers = rtl.search_sources(cx);
                assert!(buffers["top.sv"].contains("draft"));
                assert!(buffers["rtl/uart.v"].contains("module uart"));
            })
        });
    }

    #[gpui::test]
    fn explorer_commands_touch_disk_and_manual_refresh_preserves_drafts(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let (ide, cx) = cx.add_window_view(|w, cx| {
            Ide::with_project(Project::open(root).unwrap(), "Ready".into(), w, cx)
        });
        cx.simulate_keystrokes("ctrl-shift-n");
        cx.simulate_input("drivers/uart");
        cx.simulate_keystrokes("enter");
        assert!(root.join("drivers/uart").is_dir());
        cx.simulate_keystrokes("ctrl-n");
        cx.simulate_input("drivers/uart/lib.mbr");
        cx.simulate_keystrokes("enter");
        let file = root.join("drivers/uart/lib.mbr");
        assert!(file.is_file());
        cx.simulate_input("// draft");
        fs::write(&file, "// outside").unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        cx.simulate_keystrokes("f1");
        cx.simulate_input("Refresh folder");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.read(|cx| {
            let s = ide.read(cx);
            assert!(s.folders.scan.is_none());
            assert!(s.project.dirs.contains("empty"));
            assert_eq!(s.folders.conflicts, ["drivers/uart/lib.mbr"]);
            assert!(s.panel == Panel::Output);
            assert!(s.project.dirty(&s.project.active));
            assert_eq!(s.current().unwrap().read(cx).value().as_ref(), "// draft");
        });
        cx.simulate_keystrokes("ctrl-s");
        assert_eq!(fs::read_to_string(&file).unwrap(), "// outside");
        cx.simulate_keystrokes("f1");
        cx.simulate_input("Reload active file");
        cx.simulate_keystrokes("enter");
        cx.cx.simulate_prompt_answer("Discard and reload");
        cx.run_until_parked();
        cx.read(|cx| {
            let s = ide.read(cx);
            assert!(s.folders.conflicts.is_empty());
            assert_eq!(s.current().unwrap().read(cx).value().as_ref(), "// outside");
            assert!(!s.project.dirty(&s.project.active));
        });
        cx.simulate_keystrokes("f1");
        cx.simulate_input("Rename file");
        cx.simulate_keystrokes("enter");
        cx.simulate_input("drivers/renamed.mbr");
        cx.simulate_keystrokes("enter");
        let renamed = root.join("drivers/renamed.mbr");
        assert!(!file.exists() && renamed.is_file());
        cx.simulate_keystrokes("f1");
        cx.simulate_input("Delete file");
        cx.simulate_keystrokes("enter");
        cx.cx.simulate_prompt_answer("Delete");
        cx.run_until_parked();
        assert!(!renamed.exists() && root.join("drivers/uart").is_dir());
    }

    #[gpui::test]
    fn watching_an_open_folder_updates_the_editor_without_reopening(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_kit::init);
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let file = root.join("lib.mbr");
        fs::write(&file, "// disk").unwrap();
        let (ide, cx) = cx.add_window_view(|w, cx| {
            Ide::with_project(Project::open(root).unwrap(), "Ready".into(), w, cx)
        });
        cx.run_until_parked();
        let poll = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| ide.update(cx, |s, cx| s.poll_folder(Instant::now(), w, cx)));
            cx.run_until_parked();
        };
        poll(cx);
        cx.read(|cx| assert!(ide.read(cx).folders.watcher.is_some()));
        fs::write(&file, "// updated").unwrap();
        fs::create_dir(root.join("empty")).unwrap();
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            poll(cx);
            if cx.read(|cx| ide.read(cx).project.dirs.contains("empty")) {
                break;
            }
            assert!(Instant::now() < end, "Automatic refresh timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.read(|cx| {
            let s = ide.read(cx);
            assert_eq!(s.current().unwrap().read(cx).value().as_ref(), "// updated");
            assert_eq!(s.project.tabs, ["lib.mbr"]);
            assert!(!s.project.dirty("lib.mbr"));
        });
        cx.simulate_input("draft");
        fs::remove_file(&file).unwrap();
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            poll(cx);
            if cx.read(|cx| !ide.read(cx).folders.conflicts.is_empty()) {
                break;
            }
            assert!(Instant::now() < end, "Second automatic refresh timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
        cx.read(|cx| {
            let s = ide.read(cx);
            assert_eq!(s.folders.conflicts, ["lib.mbr"]);
            assert!(s.current().unwrap().read(cx).value().contains("draft"));
            assert!(s.project.dirty("lib.mbr"));
            assert!(!file.exists());
        });
    }
}

#[cfg(all(test, feature = "ui-tests"))]
#[gpui::test]
fn tree_actions_target_the_clicked_path_and_keep_the_parent(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let (ide, cx) = cx.add_window_view(|w, cx| {
        let mut p = Project::from_files(
            "Tree",
            Files::from([
                ("main.mbr".into(), "// active".into()),
                ("src/lib.mbr".into(), "// right click".into()),
            ]),
        );
        p.guest = true;
        Ide::with_project(p, "Ready".into(), w, cx)
    });
    cx.update(|w, cx| {
        ide.update(cx, |s, cx| {
            assert_eq!(s.project.active, "main.mbr");
            s.tree_action(ui::TreeAction::New, "src/lib.mbr", w, cx);
            assert_eq!(s.query.read(cx).value().to_string(), "src/");
            assert_eq!(s.query.read(cx).selected_range(), 4..4);
            s.dismiss(w, cx);
            s.tree_action(ui::TreeAction::Rename, "src/lib.mbr", w, cx);
            assert_eq!(s.query.read(cx).selected_range(), 4..11);
            s.query
                .update(cx, |q, cx| q.set_value("src/new.mbr", w, cx));
            s.submit(w, cx);
            assert_eq!(s.project.files["src/new.mbr"], "// right click");
            assert_eq!(s.project.files["main.mbr"], "// active");
            assert!(!s.project.files.contains_key("src/lib.mbr"));
            s.tree_action(ui::TreeAction::Entry, "src/new.mbr", w, cx);
            assert_eq!(s.project.entry, "src/new.mbr");
        })
    });
}
