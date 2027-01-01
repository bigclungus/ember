//! Native notifications invalidate a folder snapshot. The editor does the
//! actual rescan and conflict handling after the writer has settled.
use anyhow::{Result, ensure};
use notify::{
    Config, Event, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _,
    event::{CreateKind, ModifyKind, RemoveKind},
};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const QUIET: Duration = Duration::from_millis(180);

pub struct Watcher {
    _backend: RecommendedWatcher,
    changed: Arc<AtomicBool>,
    due: Option<Instant>,
}

impl Watcher {
    pub fn new(root: &Path) -> Result<Self> {
        ensure!(root.symlink_metadata()?.is_dir(), "Expected a local folder");
        let root = root.canonicalize()?;
        let base = root.clone();
        let changed = Arc::new(AtomicBool::new(false));
        let flag = changed.clone();
        // The recommended_watcher shortcut follows symlinks. This option
        // can only be set when constructing the platform watcher.
        let config = Config::default()
            .with_follow_symlinks(false)
            .with_event_kinds(EventKindMask::CORE & !EventKindMask::MODIFY_META);
        let mut backend = RecommendedWatcher::new(
            move |result: notify::Result<Event>| {
                // An overflow or backend error can mean missed notifications.
                // Collapse the whole burst into a single request to rescan.
                if result.as_ref().map_or(true, |event| relevant(&base, event)) {
                    flag.store(true, Ordering::Relaxed);
                }
            },
            config,
        )?;
        backend.watch(&root, RecursiveMode::Recursive)?;
        Ok(Self {
            _backend: backend,
            changed,
            due: None,
        })
    }

    pub fn poll(&mut self, now: Instant) -> bool {
        if self.changed.swap(false, Ordering::Relaxed) {
            self.due = Some(now + QUIET);
        }
        self.due.take_if(|due| now >= *due).is_some()
    }
}

fn relevant(root: &Path, event: &Event) -> bool {
    use EventKind::*;
    if event.need_rescan() {
        return true;
    }
    if matches!(
        event.kind,
        Access(_) | Modify(ModifyKind::Metadata(_)) | Other
    ) {
        return false;
    }
    // Rename may contain both paths. An editor often renames a hidden
    // temporary file over the real source in one atomic operation.
    event.paths.iter().any(|path| {
        let Some(relative) = path.strip_prefix(root).ok().and_then(Path::to_str) else {
            return false;
        };
        if relative.is_empty() {
            return matches!(event.kind, Remove(_) | Modify(ModifyKind::Name(_)));
        }
        let name = relative.replace(std::path::MAIN_SEPARATOR, "/");
        if !super::valid_path(&name) || name.split('/').any(super::excluded) {
            return false;
        }
        if super::supported(&name) || super::rtl_path(Path::new(&name)) {
            return true;
        }
        match event.kind {
            Create(CreateKind::Folder) | Remove(RemoveKind::Folder) => true,
            Create(CreateKind::File) | Remove(RemoveKind::File) => false,
            Create(_) | Remove(_) | Modify(ModifyKind::Name(_)) | Any => {
                // Some backends don't distinguish files from directories.
                // After removal an untyped path might have been a folder.
                match path.symlink_metadata() {
                    Ok(meta) => meta.is_dir(),
                    Err(_) => {
                        !name.ends_with('~')
                            && !matches!(super::ext(&name).as_str(), "tmp" | "swp" | "bak" | "part")
                    }
                }
            }
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, thread};

    fn wait(watcher: &mut Watcher, action: &str) {
        let timeout = Instant::now() + Duration::from_secs(5);
        while !watcher.poll(Instant::now()) {
            assert!(Instant::now() < timeout, "No notification for {action}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn native_folder_changes_debounce_and_reading_does_not_retrigger() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let main = root.join("main.mbr");
        let nested = root.join("src");
        let moved = nested.join("main.mbr");
        fs::write(&main, "old")?;
        fs::write(root.join("lib.mbr"), "unchanged")?;
        #[cfg(unix)]
        let outside = tempfile::tempdir()?;
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path(), root.join("external"))?;
        let mut watcher = Watcher::new(root)?;
        fs::write(&main, "new")?;
        wait(&mut watcher, "source edit");
        fs::create_dir(&nested)?;
        wait(&mut watcher, "empty folder");
        let rtl = nested.join("top.sv");
        fs::write(&rtl, "module top; endmodule")?;
        wait(&mut watcher, "RTL file");
        let project = super::super::Project::open(root)?;
        assert!(project.rtl_files.contains("src/top.sv"));
        assert!(!project.files.contains_key("src/top.sv"));
        fs::remove_file(&rtl)?;
        wait(&mut watcher, "RTL removal");
        fs::rename(&main, &moved)?;
        wait(&mut watcher, "rename");
        fs::write(&moved, "nested")?;
        wait(&mut watcher, "nested edit");
        fs::remove_file(&moved)?;
        wait(&mut watcher, "file removal");
        fs::remove_dir(&nested)?;
        wait(&mut watcher, "directory removal");

        fs::write(root.join(".tmp.mbr"), "temporary")?;
        fs::write(root.join("notes.txt"), "ignored")?;
        #[cfg(unix)]
        fs::write(outside.path().join("other.mbr"), "outside")?;
        let until = Instant::now() + QUIET * 3;
        while Instant::now() < until {
            let snapshot = super::super::Project::open(root)?;
            assert_eq!(snapshot.files["lib.mbr"], "unchanged");
            assert!(!watcher.poll(Instant::now()), "unnecessary rescan");
            thread::sleep(Duration::from_millis(25));
        }
        Ok(())
    }
}
