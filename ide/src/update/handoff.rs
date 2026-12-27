//! Keep the window open during download. A second, unprivileged instance
//! owns the staged file and waits for both consent and the editor's exit.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
};

const MODE: &str = "--prepare-update";

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub enum Resume {
    Folder(PathBuf),
    Workspace(String),
}

impl Resume {
    pub fn open(&self) -> Result<crate::Project> {
        match self {
            Self::Folder(root) => crate::Project::open(root),
            Self::Workspace(name) => crate::Project::load(name),
        }
    }

    fn launch(&self, exe: &Path) -> Result<()> {
        let mut next = Command::new(exe);
        match self {
            Self::Folder(root) => next.arg(root),
            Self::Workspace(name) => next.arg("--workspace").arg(name),
        };
        next.stdin(Stdio::null())
            .stdout(Stdio::null())
            .spawn()
            .context("Could not restart Ember")?;
        Ok(())
    }
}

pub struct Recovery {
    pub resume: Resume,
    pub error: String,
    pub manual: Option<String>,
}

pub struct Pending(Child);
impl Pending {
    // No archive, install target, digest or package command comes from argv.
    pub fn start(version: &str) -> Result<Self> {
        let mut child = Self(
            Command::new(std::env::current_exe()?)
                .args([MODE, version])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut ready = String::new();
        BufReader::new(child.0.stdout.take().unwrap())
            .take(4096)
            .read_line(&mut ready)?;
        ensure!(
            ready.trim() == "verified",
            "{}",
            if ready.is_empty() {
                "The update helper stopped before verification"
            } else {
                ready.trim()
            }
        );
        Ok(child)
    }

    pub fn commit(mut self, resume: &Resume) -> Result<ChildStdin> {
        let bytes = serde_json::to_vec(resume)?;
        ensure!(bytes.len() <= 65536, "Workspace path too long");
        let mut pipe = self.0.stdin.take().unwrap();
        pipe.write_all(&bytes)?;
        Ok(pipe)
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(pipe) = self.0.stdin.take() {
            drop(pipe);
            // No commit. EOF alone tells the helper to discard the download.
            let _ = self.0.wait();
        }
    }
}

fn decision(reader: impl Read) -> Result<Option<Resume>> {
    let mut data = Vec::new();
    reader.take(65537).read_to_end(&mut data)?;
    ensure!(data.len() <= 65536, "Invalid update request");
    if data.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&data)?))
}

struct Download {
    update: Update,
    path: PathBuf,
    _stage: tempfile::TempDir,
}

impl Download {
    fn prepare(version: &str) -> Result<Self> {
        let update = check()
            .map_err(anyhow::Error::msg)?
            .context("No update available")?;
        ensure!(
            version == update.version,
            "Release changed. Check for updates again."
        );
        let stage = tempfile::tempdir()?;
        let path = stage.path().join(update.package.asset(version));
        let mut response = client(180).get(&update.url).call()?;
        update.verify(response.body_mut().as_reader(), File::create(&path)?)?;
        Ok(Self {
            update,
            path,
            _stage: stage,
        })
    }

    fn apply(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        if !matches!(self.update.package, Package::App(_)) {
            return linux::apply_system(&self.update, &self.path);
        }
        self.update.verify(File::open(&self.path)?, io::sink())?;
        replace(&self.path, &self.update.version)
    }

    // Only expose a manual fallback when the system could not install a
    // package. Verify the cached copy again before displaying its command.
    fn manual(&self) -> Option<String> {
        #[cfg(target_os = "linux")]
        if !matches!(self.update.package, Package::App(_)) {
            let dirs = directories::ProjectDirs::from("us", "Clungus", "Ember")?;
            let path = linux::save_package(
                &self.update,
                File::open(&self.path).ok()?,
                &dirs.cache_dir().join("updates"),
            )
            .ok()?;
            return linux::install_command(self.update.package, &path).ok();
        }
        None
    }
}

/// Called before GPUI starts. Only a failed install or failed relaunch
/// needs to show a window in the helper process itself.
pub fn startup() -> Option<Recovery> {
    let mut args = std::env::args_os().skip(1);
    let mode = args.next()?;
    let version = args.next().unwrap_or_default();
    let version = version.to_str().unwrap_or_default();
    #[cfg(target_os = "linux")]
    if mode == "--install-system-update" {
        match linux::install_system(version) {
            Ok(()) => std::process::exit(0),
            Err(e) => {
                eprintln!("{e:#}");
                std::process::exit(1)
            }
        }
    }
    if mode != MODE {
        return None;
    }
    let prepared = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .and_then(|exe| Ok((exe, Download::prepare(version)?)));
    let (exe, download) = match prepared {
        Ok(values) => values,
        Err(e) => {
            println!("Could not prepare Ember update. {e:#}");
            std::process::exit(1);
        }
    };
    println!("verified");
    let _ = io::stdout().flush();
    let outcome = match decision(io::stdin().lock()) {
        Ok(Some(resume)) => {
            let (error, manual) = match download.apply() {
                Ok(()) => match resume.launch(&exe) {
                    Ok(()) => {
                        drop(download);
                        std::process::exit(0);
                    }
                    Err(e) => (
                        format!("Update installed. Restart Ember manually. {e:#}"),
                        None,
                    ),
                },
                Err(e) => (
                    format!("Could not install Ember {version}. {e:#}"),
                    download.manual(),
                ),
            };
            Recovery {
                resume,
                error,
                manual,
            }
        }
        _ => {
            drop(download);
            std::process::exit(0);
        }
    };
    Some(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_handoff_allows_installation() {
        assert_eq!(decision(&b""[..]).unwrap(), None);
        assert!(decision(&b"{\"Workspace\":\"oops"[..]).is_err());
        assert!(decision(&vec![b' '; 65537][..]).is_err());
        for resume in [
            Resume::Workspace("My project".into()),
            Resume::Folder(PathBuf::from("a b/𝜋")),
        ] {
            let input = serde_json::to_vec(&resume).unwrap();
            assert_eq!(decision(&input[..]).unwrap(), Some(resume));
        }
    }
}

#[cfg(all(test, unix))]
#[test]
fn handoff_waits_for_editor_exit_and_reopens_the_workspace() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let marker = dir.path().join("received");
    // A real child process observes EOF just like the installer. No system
    // package manager or running installation is touched in this test.
    let child = Command::new("/bin/sh")
        .args(["-c", "cat > input && mv input received"])
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .spawn()?;
    let pending = Pending(child);
    let resume = Resume::Workspace("Project with spaces".into());
    let pipe = pending.commit(&resume)?;
    assert!(!marker.exists());
    drop(pipe);
    let wait_for = |path: &Path| -> Result<()> {
        for _ in 0..200 {
            if path.exists() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        anyhow::bail!("Relaunch timeout")
    };
    wait_for(&marker)?;
    let resume = decision(File::open(marker)?)?.unwrap();
    let exe = dir.path().join("mock ide");
    std::fs::write(
        &exe,
        r#"#!/bin/sh
cd "$(dirname "$0")" && printf '%s\n' "$@" >args && mv args restarted
"#,
    )?;
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o700))?;
    let restarted = dir.path().join("restarted");
    resume.launch(&exe)?;
    wait_for(&restarted)?;
    assert_eq!(
        std::fs::read_to_string(restarted)?,
        "--workspace\nProject with spaces\n"
    );
    Ok(())
}
