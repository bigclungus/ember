//! Update from published IDE releases, never from a branch or Actions artifact.
//! The GitHub repository is the trust root. Download and install off the UI thread.
use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Write},
    time::Duration,
};

#[cfg(any(test, not(target_os = "linux")))]
use std::path::Path;
#[cfg(target_os = "linux")]
mod linux;

#[derive(Clone, Copy, Debug)]
enum Package {
    App(&'static str),
    #[cfg(target_os = "linux")]
    Arch,
    #[cfg(target_os = "linux")]
    Deb,
    #[cfg(target_os = "linux")]
    Rpm,
}

impl Package {
    fn asset(self, _version: &str) -> String {
        match self {
            Self::App(name) => name.to_owned(),
            #[cfg(target_os = "linux")]
            Self::Arch => format!("ember-ide-{_version}-1-x86_64.pkg.tar.zst"),
            #[cfg(target_os = "linux")]
            Self::Deb => format!("ember-ide_{_version}-1_amd64.deb"),
            #[cfg(target_os = "linux")]
            Self::Rpm => format!("ember-ide-{_version}-1.x86_64.rpm"),
        }
    }
}

pub mod handoff;

const REPO: &str = "bigclungus/ember";
const MAX_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Update {
    package: Package,
    pub version: String,
    url: String,
    size: u64,
    hash: [u8; 32],
}

fn client(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .user_agent(concat!("ember-ide/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout_global(Some(Duration::from_secs(seconds)))
        .build()
        .new_agent()
}

fn select(releases: &[Release], package: Package, current: &Version) -> Result<Option<Update>> {
    let Some((version, asset)) = releases
        .iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let v = Version::parse(r.tag_name.strip_prefix("ide-v")?).ok()?;
            let name = package.asset(&v.to_string());
            let asset = r.assets.iter().find(|a| a.name == name)?;
            Some((v, asset))
        })
        .filter(|(v, _)| v > current && v.pre.is_empty() && v.build.is_empty())
        .max_by(|a, b| a.0.cmp(&b.0))
    else {
        return Ok(None);
    };
    ensure!((1..=MAX_BYTES).contains(&asset.size), "Invalid update size");
    let digest = asset
        .digest
        .as_deref()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context("Missing GitHub SHA-256 digest")?;
    let mut hash = [0; 32];
    hex::decode_to_slice(digest, &mut hash).context("Invalid update digest")?;
    let name = &asset.name;
    Ok(Some(Update {
        package,
        url: format!("https://github.com/{REPO}/releases/download/ide-v{version}/{name}"),
        version: version.to_string(),
        size: asset.size,
        hash,
    }))
}

pub fn check() -> Result<Option<Update>, String> {
    let package = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Package::App("Ember-macos-arm64.zip"),
        ("windows", "x86_64") => Package::App("Ember-windows-x64.exe"),
        #[cfg(target_os = "linux")]
        ("linux", "x86_64") => linux::package().map_err(|e| e.to_string())?,
        _ => return Ok(None),
    };
    let releases: Vec<Release> = client(12)
        .get(format!(
            "https://api.github.com/repos/{REPO}/releases?per_page=50"
        ))
        .header("Accept", "application/vnd.github+json")
        .call()
        .and_then(|mut res| {
            res.body_mut()
                .with_config()
                .limit(4 * 1024 * 1024)
                .read_json()
        })
        .map_err(|e| format!("GitHub update check failed: {e}"))?;
    select(
        &releases,
        package,
        &Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
    )
    .map_err(|e| e.to_string())
}

impl Update {
    fn verify(&self, mut reader: impl Read, mut output: impl Write) -> Result<()> {
        let mut hash = Sha256::new();
        let mut buf = [0; 65536];
        let mut total = 0;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(total <= self.size, "Update exceeds expected size");
            hash.update(&buf[..n]);
            output.write_all(&buf[..n])?;
        }
        ensure!(total == self.size, "Incomplete update");
        ensure!(hash.finalize()[..] == self.hash, "Update checksum mismatch");
        output.flush()?;
        Ok(())
    }

    pub fn label(&self) -> String {
        format!("Update to {}", self.version)
    }
    pub fn system_package(&self) -> bool {
        !matches!(self.package, Package::App(_))
    }
}

#[cfg(windows)]
fn replace(path: &Path, _: &str) -> Result<()> {
    let mut magic = [0; 2];
    File::open(path)?.read_exact(&mut magic)?;
    ensure!(&magic == b"MZ", "Invalid Windows executable");
    let exe = std::env::current_exe()?.canonicalize()?;
    replace_windows(&exe, || self_replace::self_replace(path))
}

#[cfg(any(windows, test))]
fn replace_windows(exe: &Path, install: impl FnOnce() -> std::io::Result<()>) -> Result<()> {
    // self-replace moves the running binary before copying the new one. Keep
    // a rollback copy on the same volume in case the final copy fails.
    let parent = exe.parent().context("Missing installation folder")?;
    let temp = tempfile::tempdir_in(parent).context("Install Ember in a writable folder")?;
    let backup = temp.path().join("previous.exe");
    std::fs::copy(exe, &backup)?;
    if let Err(error) = install() {
        if !exe.exists() && std::fs::rename(&backup, exe).is_err() {
            let recovery = temp.keep();
            anyhow::bail!(
                "Update failed. Recover previous.exe from {}.",
                recovery.display()
            );
        }
        return Err(error.into());
    }
    Ok(())
}

#[cfg(target_os = "linux")]
use linux::replace;

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
fn replace(_: &Path, _: &str) -> Result<()> {
    anyhow::bail!("Updates require a supported Ember package")
}

#[cfg(target_os = "macos")]
fn replace(zip: &Path, version: &str) -> Result<()> {
    let exe = std::env::current_exe()?;
    let app = exe.ancestors().nth(3).context("Install Ember.app first")?;
    ensure!(
        app.extension() == Some(std::ffi::OsStr::new("app"))
            && exe.ends_with("Contents/MacOS/ember-ide"),
        "Run this update from Ember.app"
    );
    replace_bundle(app, zip, version)
}

#[cfg(target_os = "macos")]
fn replace_bundle(app: &Path, zip: &Path, version: &str) -> Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt, process::Command};
    let parent = app.parent().context("Missing application folder")?;
    let stage = tempfile::tempdir_in(parent).context("Move Ember.app to a writable folder")?;
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(zip)
            .arg(stage.path())
            .status()?
            .success(),
        "Failed to unpack Ember"
    );
    let next = stage.path().join("Ember.app");
    let plist = next.join("Contents/Info.plist");
    let metadata = Command::new("/usr/bin/plutil")
        .args(["-extract", "CFBundleShortVersionString", "raw", "-o", "-"])
        .arg(plist)
        .output()?;
    ensure!(
        metadata.status.success() && String::from_utf8_lossy(&metadata.stdout).trim() == version,
        "Unexpected application version"
    );
    let requirement = signing_requirement(app)?;
    verify_signature(&next, &requirement)?;
    let old = CString::new(app.as_os_str().as_bytes())?;
    let new = CString::new(next.as_os_str().as_bytes())?;
    // SAFETY: Both paths are NUL-terminated and live through the call. Swap the
    // whole bundle atomically on the same volume. Failure leaves Ember in place.
    if unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_SWAP) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn signing_requirement(app: &Path) -> Result<String> {
    let identity = std::process::Command::new("/usr/bin/codesign")
        .args(["-dv", "--verbose=4"])
        .arg(app)
        .output()?;
    ensure!(
        identity.status.success(),
        "Cannot read the installed app’s identity"
    );
    let info = String::from_utf8_lossy(&identity.stderr);
    let mut rule = String::from(r#"identifier "us.clung.ember.ide""#);
    if !info.lines().any(|s| s == "Signature=adhoc") {
        let team = info
            .lines()
            .find_map(|s| s.strip_prefix("TeamIdentifier="))
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric()))
            .context("Missing signing team")?;
        rule.push_str(&format!(
            r#" and anchor apple generic and certificate leaf[subject.OU] = "{team}""#
        ));
    }
    Ok(rule)
}

#[cfg(target_os = "macos")]
fn verify_signature(app: &Path, rule: &str) -> Result<()> {
    // codesign interprets the argument to -R as a filename unless it starts
    // with '='. Pass the literal expression as one argument, without a shell.
    let result = std::process::Command::new("/usr/bin/codesign")
        .args(["--verify", "--strict"])
        .arg(format!("-R={rule}"))
        .arg(app)
        .output()
        .context("Could not run macOS signature verification")?;
    match result.status.code() {
        Some(0) => Ok(()),
        Some(3) => anyhow::bail!("Update does not match Ember’s bundle ID or signing team"),
        _ => anyhow::bail!(
            "macOS could not verify the downloaded app ({})",
            result.status
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires packaged Ember apps, run after signing"]
    fn macos_package_upgrade() -> Result<()> {
        use std::process::Command;
        let previous = std::env::var_os("EMBER_TEST_PREVIOUS_ZIP").context("previous archive")?;
        let archive = std::env::var_os("EMBER_TEST_NEXT_ZIP").context("new archive")?;
        let zip = Path::new(&archive);
        let dest = tempfile::tempdir()?;
        let app = dest.path().join("Ember.app");
        ensure!(
            Command::new("/usr/bin/ditto")
                .args(["-x", "-k"])
                .arg(previous)
                .arg(dest.path())
                .status()?
                .success()
        );
        let rule = signing_requirement(&app)?;
        ensure!(
            rule.contains("certificate leaf[subject.OU]"),
            "Expected a Developer ID build"
        );
        // Reproduce the pre-0.1.4 check on a known signed app without logging
        // the certificate identity. The filename form must not pass.
        let old_check = Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict", "-R", &rule])
            .arg(&app)
            .output()?;
        ensure!(!old_check.status.success());
        verify_signature(&app, &rule)?;
        ensure!(verify_signature(&app, r#"identifier "invalid.bundle""#).is_err());
        let wrong_team = format!(r#"{rule} and certificate leaf[subject.OU] = "WRONGTEAM0""#);
        ensure!(verify_signature(&app, &wrong_team).is_err());
        ensure!(replace_bundle(&app, zip, "invalid-version").is_err());
        verify_signature(&app, &rule)?;
        eprintln!(
            "Reproduced legacy update failure and rejected the wrong bundle, team and version"
        );
        replace_bundle(&app, zip, env!("CARGO_PKG_VERSION"))?;
        verify_signature(&app, &rule)?;
        ensure!(
            Command::new("/usr/sbin/spctl")
                .args(["--assess", "--type", "execute"])
                .arg(&app)
                .output()?
                .status
                .success()
        );
        let installed = Command::new(app.join("Contents/MacOS/ember-ide"))
            .arg("--version")
            .output()?;
        ensure!(
            installed.status.success()
                && String::from_utf8_lossy(&installed.stdout)
                    .trim()
                    .ends_with(env!("CARGO_PKG_VERSION"))
        );
        std::fs::write(app.join("Contents/Resources/Ember.icns"), b"corrupt")?;
        ensure!(
            verify_signature(&app, &rule).is_err(),
            "Accepted tampered resources"
        );
        eprintln!(
            "Updated the signed app atomically and verified the installed version and Gatekeeper assessment"
        );
        Ok(())
    }
    pub(super) fn release(tag: &str, name: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: name.into(),
                size: 2,
                digest: Some(format!("sha256:{:x}", Sha256::digest(b"ok"))),
            }],
        }
    }
    #[test]
    fn stable_newer_ide_for_current_platform_only() {
        let current = Version::new(0, 2, 0);
        let mut items = vec![
            release("ide-v0.2.0", "exe"),
            release("ide-v1.0.0-alpha", "exe"),
            release("v1.0.0", "exe"),
            release("ide-v2.0.0", "zip"),
            release("ide-v3.0.0", "exe"),
        ];
        items.last_mut().unwrap().draft = true;
        assert!(
            select(&items, Package::App("exe"), &current)
                .unwrap()
                .is_none()
        );
        items.push(release("ide-v0.10.0", "exe"));
        items.push(release("ide-v0.9.0", "exe"));
        assert_eq!(
            select(&items, Package::App("exe"), &current)
                .unwrap()
                .unwrap()
                .version,
            "0.10.0"
        );
    }
    #[test]
    fn restore_previous_exe_after_install_failure() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Ember.exe");
        std::fs::write(&exe, b"old").unwrap();
        let failure = replace_windows(&exe, || {
            std::fs::rename(&exe, dir.path().join("moved.exe"))?;
            Err(std::io::Error::other("installation failed"))
        });
        assert!(failure.is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"old");
    }
    #[test]
    fn require_exact_size_and_github_digest() {
        let mut item = release("ide-v1.0.0", "zip");
        let pick = |r| select(&[r], Package::App("zip"), &Version::new(0, 0, 0));
        item.assets[0].digest = None;
        assert!(pick(item).is_err());
        let update = pick(release("ide-v1.0.0", "zip")).unwrap().unwrap();
        for bad in ["o", "ox", "ok!"] {
            assert!(update.verify(bad.as_bytes(), Vec::new()).is_err());
        }
        let mut out = Vec::new();
        update.verify(&b"ok"[..], &mut out).unwrap();
        assert_eq!(out, b"ok");
    }
}

#[cfg(all(test, debug_assertions, feature = "ui-tests"))]
#[gpui::test]
fn mode_switch_preserves_toolbar_and_update_access(cx: &mut gpui::TestAppContext) {
    use crate::{Ide, Panel, Project};
    use gpui::{Modifiers, px, size};
    cx.update(gpui_kit::init);
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("main.mbr"), "fn main() {}").unwrap();
    let (ide, cx) = cx.add_window_view(|w, c| {
        let mut ide =
            Ide::with_project(Project::open(folder.path()).unwrap(), "Ready".into(), w, c);
        ide.activity_bar = true;
        ide.update = select(
            &[tests::release("ide-v1.0.0", "exe")],
            Package::App("exe"),
            &Version::new(0, 1, 0),
        )
        .unwrap();
        ide
    });
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.run_until_parked();
        cx.update(|w, c| w.draw(c).clear(c));
        ["Software", "RTL", "quick", "install", "run"].map(|key| {
            cx.debug_bounds(key)
                .unwrap_or_else(|| panic!("{key} missing"))
        })
    };
    for width in [950., 1080., 1440.] {
        cx.simulate_resize(size(px(width), px(700.)));
        let bounds = draw(cx);
        let share = cx.debug_bounds("collab").unwrap();
        cx.simulate_click(share.center(), Modifiers::none());
        cx.read(|c| assert!(ide.read(c).panel == Panel::Share));
        cx.simulate_click(bounds[1].center(), Modifiers::none());
        assert_eq!(draw(cx), bounds);
        cx.read(|c| assert!(ide.read(c).rtl_active));
        assert_eq!(cx.debug_bounds("collab").unwrap(), share);
        cx.simulate_click(share.center(), Modifiers::none());
        cx.read(|c| assert!(ide.read(c).rtl_active && ide.read(c).panel != Panel::Share));
        cx.simulate_click(share.center(), Modifiers::none());
        cx.read(|c| assert!(ide.read(c).rtl_active && ide.read(c).panel == Panel::Share));
        cx.simulate_click(bounds[0].center(), Modifiers::none());
        assert_eq!(draw(cx), bounds);
        cx.read(|c| assert!(!ide.read(c).rtl_active && ide.read(c).panel == Panel::Share));
        cx.simulate_click(share.center(), Modifiers::none());
    }
}
