//! Disk operations commit before the caller updates editor buffers and tabs.
use super::*;
use tempfile::TempPath;

impl Project {
    fn local_root(&self) -> Result<&Path> {
        ensure!(!self.guest, "Fork the temporary workspace first");
        self.root
            .as_deref()
            .ok_or_else(|| anyhow!("Open a local folder first"))
    }

    fn saved_file(&self, path: &str) -> Result<PathBuf> {
        let root = self.local_root()?;
        ensure!(valid(path) && self.files.contains_key(path), "Read only");
        ensure!(!self.dirty(path), "Save {path} first");
        let file = destination(root, path, false)?;
        ensure!(
            file.symlink_metadata()?.is_file() && file.canonicalize()?.starts_with(root),
            "The file at {path} was replaced. Refresh the folder."
        );
        let mut open = fs::OpenOptions::new();
        open.read(true);
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        {
            use std::os::unix::fs::OpenOptionsExt;
            open.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
            open.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        ensure!(
            read(open.open(&file)?)? == self.disk[path],
            "{path} changed on disk. Refresh the folder first."
        );
        Ok(file)
    }

    pub fn create_local(&mut self, path: &str, text: &str) -> Result<()> {
        let root = self.local_root()?;
        self.validate_new_file(path)?;
        ensure!(text.len() <= 1_000_000, "File exceeds 1 MB");
        ensure!(
            self.disk.len() < 512
                && self.disk.values().map(String::len).sum::<usize>() + text.len() <= 8_000_000,
            "Select a smaller project"
        );
        let target = destination(root, path, true)?;
        atomic(&target, |f| Ok(f.write_all(text.as_bytes())?), true)?;
        self.disk.insert(path.into(), text.into());
        self.dirs.extend(parents(path).map(str::to_owned));
        Ok(())
    }

    pub fn rename_local(&mut self, old: &str, new: &str) -> Result<()> {
        let root = self.local_root()?;
        self.validate_new_file(new)?;
        let source = self.saved_file(old)?;
        let target = destination(root, new, true)?;
        // Reuse tempfile's no-replace move. This is the user's original file,
        // so even a failed move must never trigger TempPath's drop cleanup.
        let mut path = TempPath::try_from_path(source)?;
        path.disable_cleanup(true);
        path.persist_noclobber(target)?;
        let text = self.disk.remove(old).unwrap();
        self.disk.insert(new.into(), text);
        self.dirs.extend(parents(new).map(str::to_owned));
        Ok(())
    }

    pub fn delete_local(&mut self, path: &str) -> Result<()> {
        fs::remove_file(self.saved_file(path)?)?;
        self.disk.remove(path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_operations_update_disk_and_leave_buffers_to_the_editor() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut p = Project::open(root)?;
        let old = "app/ember.toml";
        let new = "lib/src/ember.toml";
        let text = "[dependencies]\r\n";
        p.create_local(old, text)?;
        assert_eq!(fs::read_to_string(root.join(old))?, text);
        assert_eq!(p.disk[old], text);
        assert!(p.dirs.contains("app"));
        assert!(p.files.is_empty());

        p.files.insert(old.into(), text.into());
        p.rename_local(old, new)?;
        assert!(!root.join(old).exists());
        assert_eq!(fs::read_to_string(root.join(new))?, text);
        assert!(!p.disk.contains_key(old));
        assert_eq!(p.disk[new], text);
        assert_eq!(p.files[old], text);
        assert_eq!(p.dirs, Project::open(root)?.dirs);

        p.files.remove(old);
        p.files.insert(new.into(), text.into());
        p.delete_local(new)?;
        assert!(!root.join(new).exists());
        assert!(p.disk.is_empty());
        assert_eq!(p.files[new], text);
        assert_eq!(p.dirs, Project::open(root)?.dirs);
        Ok(())
    }

    #[test]
    fn local_operations_reject_conflicts_without_losing_either_copy() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = "main.mbr";
        fs::write(root.join(file), "saved")?;
        let mut p = Project::open(root)?;
        fs::write(root.join("taken.mbr"), "existing")?;
        assert!(p.create_local("taken.mbr", "new").is_err());
        assert!(p.rename_local(file, "taken.mbr").is_err());
        assert_eq!(fs::read_to_string(root.join("taken.mbr"))?, "existing");

        p.files.insert(file.into(), "draft".into());
        assert!(p.rename_local(file, "new.mbr").is_err());
        assert!(p.delete_local(file).is_err());
        assert_eq!(fs::read_to_string(root.join(file))?, "saved");
        assert_eq!(p.files[file], "draft");

        p.files = p.disk.clone();
        fs::write(root.join(file), "external")?;
        assert!(p.rename_local(file, "new.mbr").is_err());
        assert!(p.delete_local(file).is_err());
        assert!(!root.join("new.mbr").exists());
        assert_eq!(fs::read_to_string(root.join(file))?, "external");
        assert_eq!(p.disk[file], "saved");
        Ok(())
    }

    #[test]
    fn local_operations_require_a_writable_workspace_and_valid_paths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::write(root.join("main.mbr"), "saved")?;
        let mut p = Project::open(root)?;
        for path in [
            "../outside.mbr",
            "target/hidden.mbr",
            "MAIN.mbr",
            "other.txt",
        ] {
            assert!(p.create_local(path, "new").is_err());
            assert!(p.rename_local("main.mbr", path).is_err());
        }
        p.guest = true;
        assert!(p.create_local("other.mbr", "").is_err());
        assert!(p.rename_local("main.mbr", "other.mbr").is_err());
        assert!(p.delete_local("main.mbr").is_err());
        p.guest = false;
        p.root = None;
        assert!(p.create_local("other.mbr", "").is_err());
        assert!(p.rename_local("main.mbr", "other.mbr").is_err());
        assert!(p.delete_local("main.mbr").is_err());
        assert_eq!(fs::read_to_string(root.join("main.mbr"))?, "saved");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn replaced_symlinks_never_redirect_local_operations() -> Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let root = dir.path();
        let external = outside.path().join("file.mbr");
        fs::write(&external, "same")?;
        fs::create_dir(root.join("src"))?;
        for path in ["src/file.mbr", "file.mbr", "main.mbr"] {
            fs::write(root.join(path), "same")?;
        }
        let mut p = Project::open(root)?;
        fs::remove_file(root.join("file.mbr"))?;
        symlink(&external, root.join("file.mbr"))?;
        fs::rename(root.join("src"), root.join("moved"))?;
        symlink(outside.path(), root.join("src"))?;
        for path in ["src/file.mbr", "file.mbr"] {
            assert!(p.rename_local(path, "new.mbr").is_err());
            assert!(p.delete_local(path).is_err());
        }
        assert!(p.create_local("src/new.mbr", "bad").is_err());
        assert!(p.rename_local("main.mbr", "src/new.mbr").is_err());
        assert!(!outside.path().join("new.mbr").exists());
        assert_eq!(fs::read_to_string(&external)?, "same");
        assert!(root.join("file.mbr").is_symlink());
        Ok(())
    }
}

// Keep the user's local tree recoverable without putting private files in a
// directory that a later git add could include. Never recursively unlink it.
pub(crate) fn trash() -> Result<PathBuf> {
    let mut dir = home()?;
    dir.set_file_name("Trash");
    Ok(dir)
}

impl Project {
    pub(super) fn change_folder_local(&self, old: &str, new: Option<&str>) -> Result<()> {
        let root = self.local_root()?;
        let source = destination(root, old, false)?;
        ensure!(
            source.symlink_metadata()?.is_dir() && source.canonicalize()?.starts_with(root),
            "Folder changed on disk. Refresh first."
        );
        // Only act on a tree the Explorer could show and the user confirmed.
        // Revalidate the directory entries as well as each saved buffer.
        let prefix = format!("{old}/");
        let mut pending = vec![source.clone()];
        let mut found = 0;
        while let Some(folder) = pending.pop() {
            for entry in fs::read_dir(folder)? {
                let entry = entry?;
                let path = entry.path();
                let name = path
                    .strip_prefix(root)?
                    .to_str()
                    .ok_or_else(|| anyhow!("Folder contains a path outside the Explorer"))?
                    .replace(std::path::MAIN_SEPARATOR, "/");
                if entry.file_type()?.is_dir() && self.dirs.contains(&name) {
                    pending.push(path);
                } else if entry.file_type()?.is_file() && self.files.contains_key(&name) {
                    self.saved_file(&name)?;
                } else {
                    return Err(anyhow!(
                        "Folder contains items outside the Explorer. Use your file manager instead."
                    ));
                }
                found += 1;
            }
        }
        ensure!(
            self.files
                .keys()
                .chain(&self.dirs)
                .filter(|p| p.starts_with(&prefix))
                .count()
                == found,
            "Folder changed on disk. Refresh first."
        );
        if let Some(new) = new {
            let target = destination(root, new, true)?;
            // Rust can replace an existing empty folder on Windows as well
            // as Unix. Reject paths created since the last Explorer scan,
            // including dangling links, before moving anything.
            ensure!(
                target
                    .symlink_metadata()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound),
                "Destination already exists or cannot be verified. Refresh the folder."
            );
            // Reserve the destination when directory replacement is available.
            #[cfg(unix)]
            fs::create_dir(&target)?;
            if let Err(e) = fs::rename(&source, &target) {
                #[cfg(unix)]
                let _ = fs::remove_dir(target);
                return Err(e.into());
            }
        } else if found == 0 {
            fs::remove_dir(source)?;
        } else {
            let dir = trash()?;
            fs::create_dir_all(&dir)?;
            ensure!(
                !dir.canonicalize()?.starts_with(root),
                "Ember trash is inside the workspace"
            );
            // Persist the slot *before* moving the directory. No destructor
            // may recursively remove its contents, even during an error.
            let slot = tempfile::Builder::new()
                .prefix("folder-")
                .tempdir_in(dir)?
                .keep();
            let target = slot.join(
                source
                    .file_name()
                    .ok_or_else(|| anyhow!("Missing folder name"))?,
            );
            if let Err(e) = fs::rename(&source, target) {
                let _ = fs::remove_dir(slot);
                return Err(anyhow!("Unable to move folder to Ember trash. {e}"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn folder_edits_keep_unlisted_and_changed_disk_files_safe() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("src"))?;
        fs::write(root.join("src/lib.mbr"), "// one")?;
        let mut p = Project::open(root)?;
        fs::write(root.join("src/notes.txt"), "private")?;
        assert!(p.change_folder("src", None).is_err());
        assert_eq!(fs::read_to_string(root.join("src/notes.txt"))?, "private");
        fs::remove_file(root.join("src/notes.txt"))?;
        fs::write(root.join("src/lib.mbr"), "// external")?;
        assert!(p.change_folder("src", Some("moved")).is_err());
        assert_eq!(p.files["src/lib.mbr"], "// one");
        fs::write(root.join("src/lib.mbr"), "// one")?;
        fs::create_dir(root.join("moved"))?;
        assert!(p.change_folder("src", Some("moved")).is_err());
        fs::remove_dir(root.join("moved"))?;
        p.change_folder("src", Some("moved"))?;
        assert!(!p.dirty("moved/lib.mbr"));
        assert_eq!(fs::read_to_string(root.join("moved/lib.mbr"))?, "// one");
        assert!(!root.join("src").exists());
        p.new_folder("empty")?;
        p.change_folder("empty", None)?;
        assert!(!root.join("empty").exists());
        Ok(())
    }
}
