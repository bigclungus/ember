mod model;
pub use model::*;
mod local;
pub(crate) use local::trash;
mod refresh;
pub(super) mod watch;

use anyhow::{Result, anyhow, ensure};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

include!(concat!(env!("OUT_DIR"), "/refs.rs"));

// Match Latch's source scan both on open and for live folder notifications.
fn rtl_path(path: &Path) -> bool {
    ember_latch::supports(path)
        && path.components().count() <= 9
        && !path.iter().any(|p| p == "obj_dir")
}

// Recheck the root and every component at write time. create_dir_all would
// follow a symlink substituted for a folder since the last disk scan.
pub(crate) fn destination(root: &Path, path: &str, create_parents: bool) -> Result<PathBuf> {
    ensure!(
        valid_path(path) && path.split('/').count() <= 32 && !path.split('/').any(excluded),
        "Choose a relative path outside hidden or generated directories"
    );
    ensure!(
        root.symlink_metadata()?.is_dir() && root.canonicalize()? == root,
        "Workspace folder changed"
    );
    for dir in parents(path) {
        let folder = root.join(dir);
        let meta = match folder.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create_parents {
                    break;
                }
                fs::create_dir(&folder)?;
                folder.symlink_metadata()?
            }
            Err(e) => return Err(e.into()),
        };
        ensure!(
            meta.is_dir() && folder.canonicalize()?.starts_with(root),
            "Invalid or changed folder {dir}"
        );
    }
    Ok(root.join(path))
}
fn home() -> Result<PathBuf> {
    let path = directories::ProjectDirs::from("us", "Clungus", "Ember")
        .ok_or_else(|| anyhow!("No app data directory"))?
        .data_local_dir()
        .join("workspaces");
    fs::create_dir_all(&path)?;
    Ok(path)
}
pub fn names() -> Result<Vec<String>> {
    Ok(fs::read_dir(home()?)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|s| s == "json"))
        .filter_map(|p| Some(p.file_stem()?.to_str()?.to_owned()))
        .collect())
}
fn store(name: &str) -> Result<PathBuf> {
    ensure!(
        !name.trim().is_empty()
            && name.len() <= 64
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " -_".contains(c))
            && valid(&format!("{name}.mbr")),
        "Use letters, digits, spaces, underscores or hyphens"
    );
    Ok(home()?.join(format!("{name}.json")))
}
pub fn read(mut f: impl Read) -> Result<String> {
    let mut text = String::new();
    f.by_ref().take(1_000_001).read_to_string(&mut text)?;
    ensure!(text.len() <= 1_000_000, "File exceeds 1 MB");
    Ok(text)
}
fn insert(files: &mut Files, path: String, data: impl Read, bytes: &mut usize) -> Result<()> {
    ensure!(
        valid(&path) && !files.keys().any(|k| k.eq_ignore_ascii_case(&path)),
        "Unsafe or duplicate path {path}"
    );
    let text = read(data)?;
    *bytes += text.len();
    ensure!(
        *bytes <= 8_000_000 && files.len() < 512,
        "Select a smaller project"
    );
    files.insert(path, text);
    Ok(())
}
pub(crate) fn atomic(
    path: &Path,
    write: impl FnOnce(&mut fs::File) -> Result<()>,
    new: bool,
) -> Result<()> {
    let mut tmp = NamedTempFile::new_in(path.parent().ok_or_else(|| anyhow!("Missing parent"))?)?;
    write(tmp.as_file_mut())?;
    if new {
        tmp.persist_noclobber(path)?;
    } else {
        if let Ok(meta) = path.metadata() {
            tmp.as_file().set_permissions(meta.permissions())?;
        }
        tmp.persist(path)?;
    }
    Ok(())
}
impl Project {
    pub const DEFAULT_NAME: &'static str = "Workspace";

    pub fn first_rtl_source(&self) -> Option<&String> {
        self.rtl_files
            .iter()
            .find(|p| p.ends_with(".sv") || p.ends_with(".v"))
            .or_else(|| self.rtl_files.first())
    }
    pub fn split_files(files: Files) -> (Files, Files) {
        files.into_iter().partition(|(path, _)| !valid_rtl(path))
    }

    pub fn set_rtl_buffers(&mut self, files: Files) {
        self.rtl_files = files.keys().cloned().collect();
        self.rtl_buffers = files;
    }

    pub fn validate_new_file(&self, path: &str) -> Result<()> {
        ensure!(valid(path), "Invalid file path {path}");
        self.validate_document(path)
    }
    pub fn validate_document(&self, path: &str) -> Result<()> {
        self.checked_dirs(Some(path), None)?;
        if let Some(root) = &self.root {
            let target = destination(root, path, false)?;
            match target.symlink_metadata() {
                Ok(_) => return Err(anyhow!("{path} already exists on disk")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }
    pub fn new_folder(&mut self, path: &str) -> Result<()> {
        ensure!(!self.guest, "Fork the temporary workspace first");
        let dirs = self.checked_dirs(None, Some(path))?;
        if let Some(root) = &self.root {
            fs::create_dir(destination(root, path, true)?)?;
        }
        self.dirs = dirs;
        Ok(())
    }

    pub fn load(name: &str) -> Result<Self> {
        Self::load_at(name, &store(name)?)
    }
    fn load_at(name: &str, path: &Path) -> Result<Self> {
        if name == Self::DEFAULT_NAME && !path.try_exists()? {
            return Ok(Self::from_files(name, Files::new()));
        }
        if name == "Starter" && !path.try_exists()? {
            let mut files = crate::hardware::starter();
            files.insert("main.mbr".into(), WELCOME.into());
            files.insert("sum.asm".into(), SUM.into());
            return Ok(Self::from_files(name, files));
        }
        let mut p: Self = serde_json::from_slice(&fs::read(path)?)?;
        p.rtl_files = p.rtl_buffers.keys().cloned().collect();
        p.dirs = p.checked_dirs(None, None)?;
        p.name = name.into();
        p.normalize();
        Ok(p)
    }
    pub fn autosave(&self) -> Result<()> {
        if self.root.is_none() && !self.guest {
            atomic(
                &store(&self.name)?,
                |file| Ok(serde_json::to_writer(file, self)?),
                false,
            )?;
        }
        Ok(())
    }
    pub fn fork(&self, name: &str) -> Result<Self> {
        self.fork_at(name, &store(name)?)
    }
    fn fork_at(&self, name: &str, path: &Path) -> Result<Self> {
        let mut p = Self::from_files(name, self.files.clone());
        p.set_rtl_buffers(self.rtl_buffers.clone());
        p.dirs = self.checked_dirs(None, None)?;
        p.entry = self.entry.clone();
        p.active = self.active.clone();
        p.breaks = self.breaks.clone();
        p.normalize();
        atomic(path, |file| Ok(serde_json::to_writer(file, &p)?), true)?;
        Ok(p)
    }
    pub fn open(path: &Path) -> Result<Self> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let mut bytes = 0;
        let mut files = Files::new();
        let mut dirs = BTreeSet::new();
        if path.is_file() {
            let mut rtl = Files::new();
            let mut zip = ZipArchive::new(fs::File::open(path)?)?;
            ensure!(zip.len() <= 5000, "Archive too large");
            for i in 0..zip.len() {
                let f = zip.by_index(i)?;
                if f.is_dir() {
                    let dir = f
                        .name()
                        .strip_suffix('/')
                        .ok_or_else(|| anyhow!("Invalid archive folder"))?;
                    ensure!(valid_path(dir), "Invalid archive folder {dir}");
                    dirs.insert(dir.to_owned());
                } else if f.is_file() && (supported(f.name()) || valid_rtl(f.name())) {
                    let name = f.name().to_owned();
                    let hdl = valid_rtl(&name);
                    let max = if hdl { 4 * 1024 * 1024 } else { 16_000_000 };
                    let mut text = String::new();
                    f.take(max + 1).read_to_string(&mut text)?;
                    bytes += text.len();
                    ensure!(
                        text.len() as u64 <= max
                            && bytes <= 16_000_000
                            && files.len() + rtl.len() < 1024
                            && (!hdl || rtl.len() < 300),
                        "Archive too large"
                    );
                    let dest = if hdl { &mut rtl } else { &mut files };
                    ensure!(dest.insert(name, text).is_none(), "Duplicate archive path");
                }
            }
            let mut p = Self::from_files(&name, files);
            p.set_rtl_buffers(rtl);
            p.dirs = dirs;
            p.dirs = p.checked_dirs(None, None)?;
            p.guest = true;
            return Ok(p);
        }
        let root = path.canonicalize()?;
        let mut rtl_files = BTreeSet::new();
        let mut pending = vec![root.clone()];
        let mut count = 0;
        while let Some(dir) = pending.pop() {
            for entry in fs::read_dir(dir)? {
                count += 1;
                ensure!(count <= 5000, "Select a smaller folder");
                let e = entry?;
                let nm = e.file_name();
                let Some(n) = nm.to_str() else { continue };
                if excluded(n) {
                    continue;
                }
                let target = e.path();
                let rel = target.strip_prefix(&root)?;
                ensure!(rel.components().count() <= 32, "Directory too deep");
                if e.file_type()?.is_dir() {
                    dirs.insert(
                        rel.to_string_lossy()
                            .replace(std::path::MAIN_SEPARATOR, "/"),
                    );
                    pending.push(target);
                } else if e.file_type()?.is_file() && rtl_path(rel) {
                    rtl_files.insert(
                        rel.to_string_lossy()
                            .replace(std::path::MAIN_SEPARATOR, "/"),
                    );
                } else if e.file_type()?.is_file() && supported(n) {
                    insert(
                        &mut files,
                        rel.to_string_lossy()
                            .replace(std::path::MAIN_SEPARATOR, "/"),
                        fs::File::open(target)?,
                        &mut bytes,
                    )?;
                }
            }
        }
        let mut p = Self::from_files(&name, files);
        p.dirs = dirs;
        p.dirs = p.checked_dirs(None, None)?;
        p.root = Some(root);
        p.rtl_files = rtl_files;
        p.disk = p.files.clone();
        Ok(p)
    }
    pub fn save(&mut self, p: &str) -> Result<()> {
        ensure!(
            !self.guest,
            "Fork the temporary workspace or export a ZIP first"
        );
        let Some(root) = &self.root else {
            return self.autosave();
        };
        let text = self.files.get(p).ok_or_else(|| anyhow!("Read only"))?;
        self.checked_dirs(None, None)?;
        let path = destination(root, p, true)?;
        if let Some(old) = self.disk.get(p) {
            ensure!(
                path.symlink_metadata()?.is_file()
                    && path.canonicalize()?.starts_with(root)
                    && fs::read_to_string(&path)? == *old,
                "{p} changed on disk. Export your edits, then choose Reload active file from disk."
            );
        }
        atomic(
            &path,
            |f| Ok(f.write_all(text.as_bytes())?),
            !self.disk.contains_key(p),
        )?;
        self.disk.insert(p.into(), text.clone());
        self.dirs.extend(parents(p).map(str::to_owned));
        Ok(())
    }
    pub fn export(&self, path: &Path, all: bool) -> Result<()> {
        atomic(
            path,
            |f| {
                if all {
                    let mut zip = ZipWriter::new(f);
                    for dir in self.checked_dirs(None, None)? {
                        zip.add_directory(format!("{dir}/"), SimpleFileOptions::default())?;
                    }
                    for (name, text) in self.workspace_files() {
                        zip.start_file(name, SimpleFileOptions::default())?;
                        zip.write_all(text.as_bytes())?;
                    }
                    zip.finish()?;
                } else {
                    f.write_all(
                        self.files
                            .get(&self.active)
                            .ok_or_else(|| anyhow!("Open a project file first"))?
                            .as_bytes(),
                    )?;
                }
                Ok(())
            },
            false,
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn default_workspace_is_blank_and_saved_work_is_preserved() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Workspace.json");
        let mut p = Project::load_at(Project::DEFAULT_NAME, &path)?;
        assert!(
            p.files.is_empty() && p.tabs.is_empty() && p.active.is_empty() && p.entry.is_empty()
        );
        assert!(!path.exists());
        let example = Project::load_at("Starter", &dir.path().join("Starter.json"))?;
        assert!(example.files.contains_key("board.toml"));
        p.files.insert("app.mbr".into(), "fn main() {}".into());
        fs::write(&path, serde_json::to_vec(&p)?)?;
        let restored = Project::load_at(Project::DEFAULT_NAME, &path)?;
        assert_eq!(restored.files, p.files);
        assert_eq!(restored.active, "app.mbr");
        Ok(())
    }
    #[test]
    fn mixed_workspace_retains_all_drafts_in_zip_fork_and_reload() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut p = Project::from_files(
            "Peer",
            Files::from([("main.mbr".into(), "fn main() {}".into())]),
        );
        p.guest = true;
        p.set_rtl_buffers(Files::from([
            ("src/top.sv".into(), "module top; endmodule".into()),
            ("src/boot.hex".into(), "7f".into()),
            ("src/opcodes.svh".into(), "`define STOP 1".into()),
        ]));
        assert!(p.validate_document("src/TOP.sv").is_err());
        assert!(p.validate_document("src/top.sv/lib.mbr").is_err());
        let zip = dir.path().join("mixed.zip");
        p.export(&zip, true)?;
        let imported = Project::open(&zip)?;
        assert_eq!(imported.rtl_buffers, p.rtl_buffers);
        let file = dir.path().join("fork.json");
        imported.fork_at("Mine", &file)?;
        let loaded = Project::load_at("Mine", &file)?;
        assert_eq!(loaded.files, p.files);
        assert_eq!(loaded.rtl_files, p.rtl_files);
        assert_eq!(loaded.rtl_buffers, p.rtl_buffers);
        assert_eq!(loaded.entry, "main.mbr");
        assert!(!loaded.guest);
        Ok(())
    }
    #[test]
    fn folder_zip_conflict() -> Result<()> {
        let dir = tempfile::tempdir()?;
        fs::create_dir(dir.path().join("sub"))?;
        fs::write(dir.path().join("sub/main.ember"), "one")?;
        fs::write(dir.path().join("lib.mbr"), "two")?;
        let mut p = Project::open(dir.path())?;
        assert_eq!(p.entry, "lib.mbr");
        p.files.insert("lib.mbr".into(), "edit".into());
        fs::write(dir.path().join("lib.mbr"), "outside")?;
        assert!(p.save("lib.mbr").is_err());
        let archive = dir.path().join("files.zip");
        p.export(&archive, true)?;
        assert_eq!(Project::open(&archive)?.files, p.files);
        assert_eq!(fs::read_to_string(dir.path().join("lib.mbr"))?, "outside");
        Ok(())
    }
    #[test]
    fn workspace_members_drive_entry_order_in_folders_and_archives() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        fs::create_dir(root.join("app"))?;
        fs::create_dir(root.join("support"))?;
        fs::write(root.join("main.mbr"), "")?;
        fs::write(root.join("app/main.ember"), "")?;
        fs::write(root.join("app/lib.mbr"), "")?;
        fs::write(root.join("support/lib.mbr"), "")?;
        fs::write(
            root.join(WORKSPACE),
            "[workspace]\nmembers=['support','app']",
        )?;
        let project = Project::open(root)?;
        assert_eq!(project.entry, "support/lib.mbr");
        assert_eq!(
            member_entries(&project.files),
            ["support/lib.mbr", "app/main.ember", "app/lib.mbr"]
        );
        let template = workspace_template(&project.files);
        assert_eq!(
            ember_compiler::Workspace::parse(&template)?.members,
            ["app", "support"]
        );
        let archive = root.join("workspace.zip");
        project.export(&archive, true)?;
        let imported = Project::open(&archive)?;
        assert_eq!(imported.entry, project.entry);
        assert_eq!(imported.files, project.files);
        Ok(())
    }

    #[test]
    fn empty_folders_survive_disk_zip_and_named_forks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("root");
        fs::create_dir_all(root.join("one/empty"))?;
        fs::create_dir(root.join(".git"))?;
        fs::create_dir(root.join("target"))?;
        let mut p = Project::open(&root)?;
        assert_eq!(p.dirs, BTreeSet::from(["one".into(), "one/empty".into()]));
        p.new_folder("one/nested/leaf")?;
        assert!(root.join("one/nested/leaf").is_dir());
        assert!(p.dirs.contains("one/nested"));
        assert!(p.files.is_empty());
        assert_eq!(p.dirs, Project::open(&root)?.dirs);
        let archive = dir.path().join("empty.zip");
        p.export(&archive, true)?;
        let mut temporary = Project::open(&archive)?;
        assert_eq!(temporary.dirs, p.dirs);
        assert!(temporary.new_folder("guest").is_err());
        let path = dir.path().join("saved.json");
        let mut fork = temporary.fork_at("Saved", &path)?;
        assert_eq!(fork.dirs, p.dirs);
        assert_eq!(Project::load_at("Saved", &path)?.dirs, p.dirs);
        fork.new_folder("extra")?;
        fs::write(&path, serde_json::to_vec(&fork)?)?;
        assert_eq!(Project::load_at("Saved", &path)?.dirs, fork.dirs);
        assert!(!root.join("extra").exists());
        Ok(())
    }

    #[test]
    fn folder_and_file_names_share_a_namespace() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut p = Project::open(dir.path())?;
        p.new_folder("a/b.mbr")?;
        for path in [
            "a",
            "A",
            "a/b.mbr",
            "a/../outside",
            "a//b",
            "a/",
            "/bad",
            "a/.git",
            "build",
            "a/node_modules",
            "CON",
            "a\\b",
        ] {
            assert!(p.new_folder(path).is_err(), "{path}");
        }
        for path in [
            "a/b.mbr",
            "a/B.mbr",
            "a/.env/main.mbr",
            "dist/test.mbr",
            "a/../out.mbr",
        ] {
            assert!(p.validate_new_file(path).is_err(), "{path}");
        }
        let file = "a/new/lib.mbr";
        p.validate_new_file(file)?;
        assert!(!dir.path().join("a/new").exists());
        p.files.insert(file.into(), "fn test() {}".into());
        assert!(p.new_folder("a/new").is_err());
        assert!(p.new_folder("a/new/lib.mbr/child").is_err());
        assert!(p.validate_new_file("a/new/lib.mbr/main.mbr").is_err());
        p.save(file)?;
        assert!(p.dirs.contains("a/new"));
        assert_eq!(fs::read_to_string(dir.path().join(file))?, "fn test() {}");
        fs::write(dir.path().join("external.mbr"), "")?;
        assert!(p.validate_new_file("external.mbr").is_err());
        assert!(p.new_folder("external.mbr/child").is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn replaced_folders_cannot_redirect_writes_through_symlinks() -> Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let outside = tempfile::tempdir()?;
        let child = dir.path().join("child");
        fs::create_dir(&child)?;
        let mut p = Project::open(dir.path())?;
        fs::remove_dir(&child)?;
        symlink(outside.path(), &child)?;
        assert!(p.new_folder("child/escape/nested").is_err());
        let file = "child/escape/lib.mbr";
        assert!(p.validate_new_file(file).is_err());
        p.files.insert(file.into(), String::new());
        assert!(p.save(file).is_err());
        assert!(!outside.path().join("escape").exists());
        Ok(())
    }

    #[test]
    fn unsafe_paths() {
        for p in [
            "../x.ts",
            "/tmp/a.asm",
            "foo\\a.ts",
            "C:/a.ts",
            "com1.mbr",
            ".git/x.ts",
            "x//y.mbr",
        ] {
            assert!(!valid(p));
        }
    }
}
