use super::Project;
use anyhow::{Result, ensure};

#[derive(Debug, Default)]
pub struct Refresh {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub updated: Vec<String>,
    pub conflicts: Vec<String>,
}

fn at_or_below(path: &str, file: &str) -> bool {
    matches!(path.as_bytes().get(file.len()), None | Some(b'/'))
        && path
            .get(..file.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(file))
}

impl Project {
    /// Merge a folder scan into the current buffers, including edits made during the scan.
    pub fn refresh(&mut self, mut fresh: Self, discard: Option<&str>) -> Result<Refresh> {
        ensure!(
            self.root.is_some() && self.root == fresh.root,
            "The open folder changed during refresh"
        );
        let mut changes = Refresh::default();
        for (path, text) in &self.files {
            if discard == Some(path.as_str())
                || !self.dirty(path)
                || fresh.disk.get(path) == Some(text)
            {
                continue;
            }

            // Keep the dirty file and its parents visible even if the disk now has
            // a directory in its place or a file in place of one of its parents.
            let mut conflict = self.disk.get(path) != fresh.disk.get(path);
            for other in fresh.disk.keys() {
                if path != other && (at_or_below(other, path) || at_or_below(path, other)) {
                    fresh.files.remove(other);
                    conflict = true;
                }
            }
            fresh.dirs.retain(|dir| {
                let blocked = at_or_below(dir, path);
                conflict |= blocked;
                !blocked
            });
            fresh.files.insert(path.clone(), text.clone());
            if conflict {
                changes.conflicts.push(path.clone());
            }
        }

        fresh.dirs = fresh.checked_dirs(None, None)?;
        // Save compares against this baseline. Never acknowledge an unseen external
        // edit or let a newly created buffer overwrite a file that appeared on disk.
        fresh.disk.retain(|p, _| fresh.files.contains_key(p));
        for path in &changes.conflicts {
            if let Some(old) = self.disk.remove(path) {
                fresh.disk.insert(path.clone(), old);
            } else {
                fresh.disk.remove(path);
            }
        }
        for (path, text) in &fresh.files {
            match self.files.get(path) {
                None => changes.added.push(path.clone()),
                Some(old) if old != text => changes.updated.push(path.clone()),
                _ => {}
            }
        }
        changes.removed = self
            .files
            .keys()
            .filter(|path| !fresh.files.contains_key(*path))
            .cloned()
            .collect();
        let closed = !self.files.is_empty() && self.active.is_empty() && self.tabs.is_empty();
        self.rtl_files = fresh.rtl_files;
        self.files = fresh.files;
        self.disk = fresh.disk;
        self.dirs = fresh.dirs;
        self.breaks.retain(|(path, line)| {
            path.contains(":/")
                || self
                    .files
                    .get(path)
                    .is_some_and(|s| *line > 0 && s.split('\n').nth(*line - 1).is_some())
        });
        self.tabs
            .retain(|p| p.contains(":/") || self.files.contains_key(p));
        if !self.files.contains_key(&self.entry) {
            self.entry = super::primary(&self.files);
        }
        if !closed && !self.tabs.contains(&self.active) {
            if let Some(tab) = self.tabs.last() {
                self.active = tab.clone();
            } else {
                self.normalize();
            }
        }
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeSet, fs};

    #[test]
    fn refresh_tracks_external_changes_and_repairs_editor_state() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        fs::write(root.join("main.mbr"), "main")?;
        fs::write(root.join("lib.mbr"), "a\nb")?;
        fs::create_dir(root.join("old"))?;
        let mut p = Project::open(root)?;
        p.breaks.extend([
            ("main.mbr".into(), 1),
            ("lib.mbr".into(), 1),
            ("lib.mbr".into(), 2),
        ]);

        fs::remove_dir(root.join("old"))?;
        fs::remove_file(root.join("main.mbr"))?;
        fs::write(root.join("lib.mbr"), "new")?;
        fs::create_dir_all(root.join("src/empty"))?;
        fs::write(root.join("src/new.mbr"), "hello")?;
        let changes = p.refresh(Project::open(root)?, None)?;
        assert_eq!(changes.added, ["src/new.mbr"]);
        assert_eq!(changes.removed, ["main.mbr"]);
        assert_eq!(changes.updated, ["lib.mbr"]);
        assert!(changes.conflicts.is_empty());
        assert_eq!(p.files, p.disk);
        assert_eq!(p.entry, "lib.mbr");
        assert_eq!(p.active, "lib.mbr");
        assert_eq!(p.tabs, ["lib.mbr"]);
        assert_eq!(p.breaks, BTreeSet::from([("lib.mbr".into(), 1)]));
        assert_eq!(p.dirs, BTreeSet::from(["src".into(), "src/empty".into()]));
        p.files.insert("lib.mbr".into(), "after".into());
        p.save("lib.mbr")?;
        assert_eq!(fs::read_to_string(root.join("lib.mbr"))?, "after");
        Ok(())
    }

    #[test]
    fn refresh_preserves_reference_tabs_and_explicitly_closed_editors() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        let mut p = Project::open(root)?;
        fs::write(root.join("main.mbr"), "main")?;
        p.refresh(Project::open(root)?, None)?;
        assert_eq!(p.active, "main.mbr");
        p.tabs
            .extend(["std://io.mbr".into(), "docs://sdk.ts".into()]);
        p.active = "docs://sdk.ts".into();
        p.refresh(Project::open(root)?, None)?;
        assert_eq!(p.tabs, ["main.mbr", "std://io.mbr", "docs://sdk.ts"]);
        assert_eq!(p.active, "docs://sdk.ts");
        p.tabs.clear();
        p.active.clear();
        fs::write(root.join("lib.mbr"), "lib")?;
        p.refresh(Project::open(root)?, None)?;
        assert!(p.active.is_empty() && p.tabs.is_empty());
        Ok(())
    }

    #[test]
    fn refresh_preserves_edits_made_during_scan_and_blocks_conflicting_saves() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        for file in ["gone.mbr", "edited.mbr", "local.mbr", "same.mbr"] {
            fs::write(root.join(file), "old")?;
        }
        let mut p = Project::open(root)?;
        fs::remove_file(root.join("gone.mbr"))?;
        fs::write(root.join("edited.mbr"), "external")?;
        fs::write(root.join("new.mbr"), "external")?;
        fs::write(root.join("same.mbr"), "mine")?;
        let fresh = Project::open(root)?;
        for file in ["gone.mbr", "edited.mbr", "new.mbr", "local.mbr", "same.mbr"] {
            p.files.insert(file.into(), "mine".into());
        }
        let changes = p.refresh(fresh, None)?;
        assert_eq!(changes.conflicts, ["edited.mbr", "gone.mbr", "new.mbr"]);
        assert!(
            changes.added.is_empty() && changes.removed.is_empty() && changes.updated.is_empty()
        );
        assert!(p.files.values().all(|text| text == "mine"));
        assert!(!p.dirty("same.mbr"));
        assert!(p.dirty("local.mbr"));
        p.save("local.mbr")?;
        for file in &changes.conflicts {
            assert!(p.dirty(file));
            assert!(p.save(file).is_err());
        }
        assert_eq!(fs::read_to_string(root.join("edited.mbr"))?, "external");
        assert_eq!(fs::read_to_string(root.join("new.mbr"))?, "external");
        assert!(!root.join("gone.mbr").exists());
        assert_eq!(
            p.refresh(Project::open(root)?, None)?.conflicts,
            changes.conflicts
        );
        p.refresh(Project::open(root)?, Some("edited.mbr"))?;
        assert_eq!(p.files["edited.mbr"], "external");
        assert!(!p.dirty("edited.mbr") && p.dirty("new.mbr"));
        p.refresh(Project::open(root)?, Some("gone.mbr"))?;
        assert!(!p.files.contains_key("gone.mbr"));
        Ok(())
    }

    #[test]
    fn refresh_keeps_dirty_paths_when_files_and_folders_swap() -> Result<()> {
        let folder = tempfile::tempdir()?;
        let root = folder.path();
        let mut p = Project::open(root)?;
        p.files.insert("first.mbr".into(), "mine".into());
        p.files.insert("second.mbr/sub.mbr".into(), "mine".into());
        fs::create_dir(root.join("first.mbr"))?;
        fs::write(root.join("first.mbr/sub.mbr"), "external")?;
        fs::write(root.join("second.mbr"), "external")?;
        fs::write(root.join("first.mbr2.mbr"), "external")?;
        let changes = p.refresh(Project::open(root)?, None)?;
        assert_eq!(changes.conflicts, ["first.mbr", "second.mbr/sub.mbr"]);
        assert_eq!(changes.added, ["first.mbr2.mbr"]);
        assert_eq!(p.dirs, BTreeSet::from(["second.mbr".into()]));
        assert_eq!(p.files.len(), 3);
        assert_eq!(p.disk.len(), 1);
        let other = tempfile::tempdir()?;
        assert!(p.refresh(Project::open(other.path())?, None).is_err());
        assert_eq!(p.files.len(), 3);
        Ok(())
    }
}
