// In-memory workspace model shared by native and browser GPUI.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
#[cfg(target_family = "wasm")]
pub const REV: &str = "";

pub type Files = BTreeMap<String, String>;
pub const WORKSPACE: &str = "ember.workspace.toml";
pub const FPGA: &str = "fpga.toml";
const ENTRIES: [&str; 4] = ["main.mbr", "main.ember", "lib.mbr", "lib.ember"];

pub fn asm(p: &str) -> bool {
    matches!(ext(p).as_str(), "asm" | "emberasm" | "s")
}
pub fn ember(p: &str) -> bool {
    matches!(ext(p).as_str(), "mbr" | "ember")
}
pub(super) fn ext(p: &str) -> String {
    p.rsplit_once('.')
        .map(|(_, x)| x.to_ascii_lowercase())
        .unwrap_or_default()
}
pub fn supported(p: &str) -> bool {
    ember(p)
        || asm(p)
        || ext(p) == "ts"
        || matches!(
            p.rsplit('/').next(),
            Some("board.toml" | "ember.toml" | "ember.lock" | WORKSPACE | FPGA | "board.json")
        )
}
pub fn valid(p: &str) -> bool {
    (supported(p) && valid_path(p)) || (cfg!(target_family = "wasm") && valid_rtl(p))
}
pub fn valid_document(p: &str) -> bool {
    (supported(p) && valid_path(p)) || valid_rtl(p)
}
pub fn valid_rtl(p: &str) -> bool {
    matches!(
        p.rsplit_once('.').map(|(_, ext)| ext),
        Some("v" | "sv" | "vh" | "svh" | "mem" | "hex" | "binmem")
    ) && valid_path(p)
        && p.split('/').count() <= 9
        && !p.split('/').any(|part| part == "obj_dir" || excluded(part))
}
pub(super) fn excluded(part: &str) -> bool {
    part.starts_with('.') || matches!(part, "target" | "node_modules" | "dist" | "build")
}
pub(super) fn valid_path(p: &str) -> bool {
    p.len() <= 1024
        && p.split('/').all(|part| {
            let name = part.split('.').next().unwrap_or("").to_ascii_uppercase();
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with([' ', '.'])
                && !part.contains(['\\', ':', '?', '*', '"', '|', '<', '>'])
                && !part.chars().any(char::is_control)
                && !matches!(name.as_str(), "NUL" | "PRN" | "AUX" | "CON")
                && !(name.len() == 4
                    && (name.starts_with("COM") || name.starts_with("LPT"))
                    && name.as_bytes()[3].is_ascii_digit())
        })
}
pub(super) fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(|(i, _)| &path[..i])
}

pub fn workspace(files: &Files) -> ember_compiler::Result<Option<ember_compiler::Workspace>> {
    files
        .get(WORKSPACE)
        .map(|text| ember_compiler::Workspace::parse(text))
        .transpose()
}

pub fn member_entries(files: &Files) -> Vec<String> {
    let mut paths = Vec::new();
    if let Ok(Some(ws)) = workspace(files) {
        for member in ws.members {
            for name in ENTRIES {
                let path = format!("{member}/{name}");
                if files.contains_key(&path) {
                    paths.push(path);
                }
            }
        }
    }
    paths
}

pub fn member_dir(path: &str) -> Option<&str> {
    let (dir, name) = path.rsplit_once('/')?;
    (ENTRIES.contains(&name) && ember_compiler::valid_path(&format!("/{dir}"))).then_some(dir)
}

pub fn fpga_template(entry: &str) -> String {
    let path = if entry.is_empty() { "main.mbr" } else { entry };
    let path = serde_json::to_string(path).unwrap();
    format!(
        "# Build & Flash compiles this workspace path even when another tab is active.\n\
         # In RTL, load the generated image with initial $readmemh(\"firmware.hex\", store);\n\
         [firmware]\nentry = {path}\nwidth = 32  # Bits per memory element (8, 16 or 32)\n"
    )
}

pub fn workspace_template(files: &Files) -> String {
    let mut dirs: BTreeSet<_> = files.keys().filter_map(|p| member_dir(p)).collect();
    if dirs.is_empty() {
        dirs.extend(["app", "std"]);
    }
    let mut dirs: Vec<_> = dirs.into_iter().collect();
    dirs.sort_by_key(|dir| {
        !ENTRIES[..2]
            .iter()
            .any(|name| files.contains_key(&format!("{dir}/{name}")))
    });
    let members = dirs
        .into_iter()
        .map(|d| format!("\"{d}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        r#"[workspace]
members = [{members}]

# Redirect Git dependencies to an editable member. Omit rev to match every revision.
# [[dependency-overrides]]
# git = "https://github.com/Centronias/ember-std"
# rev = "master"
# path = "./std"
"#
    )
}

pub fn primary(files: &Files) -> String {
    if let Some(entry) = member_entries(files).into_iter().next() {
        return entry;
    }
    files
        .keys()
        .filter(|p| ember(p))
        .min_by_key(|p| {
            let name = p.rsplit('/').next().unwrap();
            ENTRIES
                .iter()
                .position(|x| *x == name)
                .map(|r| p.matches('/').count() * ENTRIES.len() + r)
                .unwrap_or(usize::MAX)
        })
        .or_else(|| files.keys().find(|s| asm(s)))
        .cloned()
        .unwrap_or_default()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub name: String,
    pub entry: String,
    pub active: String,
    pub tabs: Vec<String>,
    pub breaks: BTreeSet<(String, usize)>,
    pub files: Files,
    /// Workspace-relative folders, including empty ones, without a trailing slash.
    pub dirs: BTreeSet<String>,
    #[serde(skip)]
    pub root: Option<PathBuf>,
    #[serde(skip)]
    pub guest: bool,
    #[serde(skip)]
    pub(crate) disk: Files,
    /// Paths only. The RTL editor owns the actual HDL buffers and saves.
    #[cfg(not(target_family = "wasm"))]
    #[serde(skip)]
    pub(crate) rtl_files: BTreeSet<String>,
    /// In-memory HDL for named workspaces, guests and archives. While hosting a
    /// folder this mirrors the published drafts, never a second disk snapshot.
    #[cfg(not(target_family = "wasm"))]
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) rtl_buffers: Files,
}
impl Project {
    /// All editable documents share a workspace-relative namespace. Local HDL
    /// buffers are hydrated at the snapshot boundary by the native editor.
    pub fn workspace_paths(&self) -> impl Iterator<Item = &String> {
        let keys = self.files.keys();
        #[cfg(not(target_family = "wasm"))]
        let keys = keys.chain(&self.rtl_files);
        keys
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn workspace_files(&self) -> impl Iterator<Item = (&String, &String)> {
        let files = self.files.iter();
        #[cfg(not(target_family = "wasm"))]
        let files = files.chain(&self.rtl_buffers);
        files
    }

    // Check the entire namespace independently of archive order. A folder
    // may be implied only by a descendant, and file and folder names must
    // remain distinct on case-insensitive filesystems.
    pub(crate) fn checked_dirs(
        &self,
        file: Option<&str>,
        folder: Option<&str>,
    ) -> Result<BTreeSet<String>> {
        let mut dirs = BTreeSet::new();
        let mut used = BTreeSet::new();
        for p in self.workspace_paths().map(String::as_str).chain(file) {
            ensure!(
                valid_document(p) && used.insert(p.to_ascii_lowercase()),
                "Invalid or duplicate file {p}"
            );
            dirs.extend(parents(p).map(str::to_owned));
        }
        for p in &self.dirs {
            ensure!(valid_path(p), "Invalid folder {p}");
            dirs.insert(p.clone());
            dirs.extend(parents(p).map(str::to_owned));
            ensure!(dirs.len() <= 5000, "Too many folders");
        }
        if let Some(p) = folder {
            ensure!(
                valid_path(p),
                "Use a relative folder path inside the workspace"
            );
            ensure!(dirs.insert(p.to_owned()), "Folder already exists");
            dirs.extend(parents(p).map(str::to_owned));
        }
        ensure!(used.len() + dirs.len() <= 5000, "Select a smaller project");
        for dir in &dirs {
            ensure!(
                used.insert(dir.to_ascii_lowercase()),
                "File or folder name conflict at {dir}"
            );
        }
        Ok(dirs)
    }
    pub fn from_files(name: &str, files: Files) -> Self {
        let mut p = Self {
            name: name.into(),
            files,
            ..Self::default()
        };
        p.normalize();
        p
    }
    pub fn normalize(&mut self) {
        if !self.files.contains_key(&self.entry) || !(ember(&self.entry) || asm(&self.entry)) {
            self.entry = primary(&self.files);
        }
        if !self.files.contains_key(&self.active) {
            self.active = if self.entry.is_empty() {
                self.files.keys().next().cloned().unwrap_or_default()
            } else {
                self.entry.clone()
            };
        }
        self.tabs.retain(|s| self.files.contains_key(s));
        if !self.active.is_empty() && !self.tabs.contains(&self.active) {
            self.tabs.push(self.active.clone());
        }
    }
    pub fn dirty(&self, p: &str) -> bool {
        self.root.is_some() && self.files.get(p) != self.disk.get(p)
    }
}

impl Project {
    /// Rename an entire folder or delete it when `new` is absent. Path strings
    /// here have no trailing slash. Check every new descendant before changing
    /// files on disk, tabs or any of the path-indexed state.
    pub(crate) fn change_folder(&mut self, old: &str, new: Option<&str>) -> Result<()> {
        ensure!(!self.guest, "Fork the temporary workspace first");
        let dirs = self.checked_dirs(None, None)?;
        ensure!(
            valid_path(old) && dirs.contains(old),
            "Folder does not exist"
        );
        let prefix = format!("{old}/");
        #[cfg(not(target_family = "wasm"))]
        ensure!(
            !self.rtl_files.iter().any(|p| p.starts_with(&prefix)),
            "Move or remove RTL sources in the project folder first"
        );
        if let Some(new) = new {
            self.checked_dirs(None, Some(new))?;
            ensure!(
                !new.starts_with(&prefix) && new != old,
                "Cannot move a folder into itself"
            );
        }
        let map = |path: &str| -> Option<String> {
            if path == old || path.starts_with(&prefix) {
                new.map(|name| format!("{name}{}", &path[old.len()..]))
            } else {
                Some(path.to_owned())
            }
        };
        let mut next = Project::default();
        next.dirs = dirs.iter().filter_map(|d| map(d)).collect();
        for path in self.files.keys() {
            if path.starts_with(&prefix) {
                ensure!(!self.dirty(path), "Save {path} first");
                ensure!(
                    !path.ends_with(".ts")
                        || !self
                            .files
                            .get("board.toml")
                            .is_some_and(|b| b.contains(&format!("/{path}"))),
                    "Detach this peripheral in board.toml first"
                );
            }
            if let Some(dest) = map(path) {
                next.files.insert(dest, String::new());
            }
        }
        next.dirs = next.checked_dirs(None, None)?;
        ensure!(
            next.files
                .keys()
                .chain(&next.dirs)
                .all(|p| p.split('/').count() <= 32),
            "Paths can have at most 32 components"
        );

        #[cfg(not(target_family = "wasm"))]
        if self.root.is_some() {
            self.change_folder_local(old, new)?;
        }

        let move_files = |files: &mut Files| {
            *files = std::mem::take(files)
                .into_iter()
                .filter_map(|(path, text)| map(&path).map(|dest| (dest, text)))
                .collect();
        };
        move_files(&mut self.files);
        move_files(&mut self.disk);
        self.dirs = next.dirs;
        self.tabs = self.tabs.iter().filter_map(|p| map(p)).collect();
        self.breaks = self
            .breaks
            .iter()
            .filter_map(|(p, l)| Some((map(p)?, *l)))
            .collect();
        self.active = map(&self.active).unwrap_or_default();
        self.entry = map(&self.entry).unwrap_or_default();
        self.normalize();
        Ok(())
    }
}

#[cfg(test)]
mod folder_tests {
    use super::*;

    #[test]
    fn move_and_delete_retarget_tabs_and_breakpoints_without_merging() -> Result<()> {
        let mut p = Project::from_files(
            "Test",
            Files::from([
                ("app/main.mbr".into(), "source".into()),
                ("application/lib.mbr".into(), "other".into()),
            ]),
        );
        p.dirs.insert("app/empty".into());
        p.breaks.insert(("app/main.mbr".into(), 5));
        for bad in ["app/sub", "application", "Application", "a/../b", ""] {
            assert!(p.change_folder("app", Some(bad)).is_err());
            assert_eq!(p.files["app/main.mbr"], "source");
        }
        p.change_folder("app", Some("src/new"))?;
        assert_eq!(p.entry, "src/new/main.mbr");
        assert_eq!(p.active, p.entry);
        assert_eq!(p.tabs, [p.entry.clone()]);
        assert!(p.breaks.contains(&(p.entry.clone(), 5)));
        assert!(p.dirs.contains("src/new/empty"));
        assert!(!p.dirs.contains("app"));
        p.change_folder("src/new", None)?;
        assert_eq!(p.entry, "application/lib.mbr");
        assert_eq!(p.files[&p.entry], "other");
        assert!(p.breaks.is_empty());
        assert_eq!(p.dirs, BTreeSet::from(["src".into(), "application".into()]));
        Ok(())
    }
}
