//! Linux keeps user installations separate from system packages.
use super::{Package, Update};
use anyhow::{Context, Result, ensure};
use flate2::bufread::GzDecoder;
use std::{
    fs::{self, File, OpenOptions, Permissions},
    io::{self, BufReader, Read, Seek},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use tempfile::NamedTempFile;

const PORTABLE: Package = Package::App("Ember-linux-x64.tar.gz");
const BIN: &str = "ember-ide";
const MAX_ELF: u64 = 512 * 1024 * 1024;
const MAX_ARCHIVE: u64 = MAX_ELF + 16 * 1024 * 1024;

pub(super) fn package() -> Result<Package> {
    let exe = std::env::current_exe()?;
    if let Some(package) = system_package(&exe, Path::new("/")) {
        return Ok(package);
    }
    portable(&exe)?;
    Ok(PORTABLE)
}

fn system_package(exe: &Path, root: &Path) -> Option<Package> {
    if exe != root.join("usr/bin/ember-ide")
        || !root
            .join("usr/share/applications/us.clung.ember.ide.desktop")
            .is_file()
    {
        return None;
    }
    [
        ("etc/arch-release", Package::Arch),
        ("etc/debian_version", Package::Deb),
        ("etc/fedora-release", Package::Rpm),
    ]
    .into_iter()
    .find_map(|(marker, package)| root.join(marker).is_file().then_some(package))
}

fn portable(exe: &Path) -> Result<()> {
    // SAFETY: geteuid takes no pointers and always returns the effective UID.
    let uid = unsafe { libc::geteuid() };
    let bin = directories::UserDirs::new()
        .context("Missing home directory")?
        .home_dir()
        .join(".local/bin");
    check_destination(exe, &bin, uid)
}

fn check_destination(exe: &Path, bin: &Path, uid: u32) -> Result<()> {
    let dir = exe.parent().context("Missing installation directory")?;
    let meta = exe
        .symlink_metadata()
        .context("Reopen Ember before updating")?;
    let parent = dir.symlink_metadata()?;
    ensure!(
        exe.file_name().is_some_and(|n| n == BIN)
            && uid != 0
            && meta.uid() == uid
            && meta.is_file()
            && meta.mode() & 0o6022 == 0
            && parent.uid() == uid
            && parent.is_dir()
            && parent.mode() & 0o022 == 0
            && (bin.canonicalize().is_ok_and(|p| p == dir)
                || dir.join("us.clung.ember.ide.desktop").is_file()),
        "For in-app updates use the Linux tarball or install-user.sh as your desktop user"
    );
    Ok(())
}

pub(super) fn replace(path: &Path, _: &str) -> Result<()> {
    let exe = std::env::current_exe()?;
    portable(&exe)?;
    unpack(path, &exe)
}

fn unpack(path: &Path, exe: &Path) -> Result<()> {
    // Never extract the archive as a tree. Only the executable should change
    // and the old inode must remain live until a complete executable is ready.
    let gzip = GzDecoder::new(BufReader::new(File::open(path)?));
    let mut archive = tar::Archive::new(gzip.take(MAX_ARCHIVE + 1));
    let mut staged = None;
    // The release uses a short, fixed path. No GNU or PAX path overrides.
    for entry in archive.entries()?.raw(true) {
        let entry = entry?;
        if entry.path_bytes().as_ref() != b"ember-ide/ember-ide" {
            continue;
        }
        let size = entry.size();
        ensure!(
            staged.is_none()
                && entry.header().entry_type().is_file()
                && (64..=MAX_ELF).contains(&size),
            "Invalid Linux executable"
        );
        staged = Some(stage_elf(entry, size, exe)?);
    }
    // Read through the gzip trailer to validate its checksum before swapping.
    let mut stream = archive.into_inner();
    io::copy(&mut stream, &mut io::sink())?;
    ensure!(stream.limit() > 0, "Linux archive exceeds size limit");
    staged.context("Missing Linux executable")?.persist(exe)?;
    Ok(())
}

fn stage_elf(mut payload: impl Read, size: u64, exe: &Path) -> Result<NamedTempFile> {
    let mut header = [0u8; 64];
    payload.read_exact(&mut header)?;
    ensure!(
        &header[..7] == b"\x7fELF\x02\x01\x01"
            && matches!(u16::from_le_bytes([header[16], header[17]]), 2 | 3)
            && header[18..20] == [62, 0],
        "Expected an x86-64 Linux executable"
    );
    let mut staged = NamedTempFile::new_in(exe.parent().context("Missing install directory")?)?;
    let count = io::copy(&mut header[..].chain(payload), &mut staged)?;
    ensure!(count == size, "Incomplete Linux executable");
    staged
        .as_file()
        .set_permissions(Permissions::from_mode(0o755))?;
    staged.as_file().sync_all()?;
    Ok(staged)
}

// Pass an already open file as stdin. No cache path, digest or command from
// the desktop user is trusted by the privileged process.
fn authorization(update: &Update, path: &Path) -> Result<Command> {
    ensure!(
        !matches!(update.package, Package::App(_)),
        "Expected a system package"
    );
    let mut input = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    ensure!(input.metadata()?.is_file(), "Expected a package file");
    update.verify(&mut input, io::sink())?;
    input.rewind()?;

    let mut command = Command::new("/usr/bin/pkexec");
    command
        .env_clear()
        .args([
            "--disable-internal-agent",
            "/usr/bin/ember-ide",
            "--install-system-update",
        ])
        .arg(&update.version)
        .stdout(Stdio::null())
        .stdin(input);
    Ok(command)
}

pub(super) fn apply_system(update: &Update, path: &Path) -> Result<()> {
    let status = authorization(update, path)?
        .status()
        .context("Could not start the system authorization dialog (pkexec)")?;
    authorization_result(status.code())
}

fn authorization_result(code: Option<i32>) -> Result<()> {
    match code {
        Some(0) => Ok(()),
        Some(126) => anyhow::bail!("Update canceled"),
        Some(127) => anyhow::bail!("Could not obtain administrator approval"),
        _ => anyhow::bail!("System package update failed"),
    }
}

// Entered before any GUI initialization. Fetch the latest release independently
// and install only the bytes verified in our own private staging directory.
pub(super) fn install_system(version: &str) -> Result<()> {
    // SAFETY: geteuid takes no pointers and always returns the effective UID.
    ensure!(
        unsafe { libc::geteuid() } == 0,
        "Administrator approval required"
    );
    let update = super::check()
        .map_err(anyhow::Error::msg)?
        .context("No newer system package available")?;
    let stage = tempfile::Builder::new()
        .prefix("ember-update-")
        .permissions(Permissions::from_mode(0o700))
        .tempdir_in("/var/cache")?;
    let status = verified_install(&update, version, io::stdin().lock(), stage.path())?.status()?;
    ensure!(status.success(), "Package manager failed ({status})");
    Ok(())
}

fn verified_install(
    update: &Update,
    version: &str,
    reader: impl Read,
    dir: &Path,
) -> Result<Command> {
    ensure!(
        version == update.version,
        "Release changed, check for updates again"
    );
    let (manager, args): (&str, &[&str]) = match update.package {
        Package::Arch => ("/usr/bin/pacman", &["-U", "--noconfirm"]),
        Package::Deb => (
            "/usr/bin/apt-get",
            &["-y", "--no-remove", "--no-install-recommends", "install"],
        ),
        Package::Rpm => ("/usr/bin/dnf", &["-y", "install"]),
        Package::App(_) => anyhow::bail!("Expected a system package"),
    };
    let package = save_package(update, reader, dir)?;
    let mut command = Command::new(manager);
    command
        .env_clear()
        .current_dir("/")
        .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
        .env("HOME", "/root")
        .env("DEBIAN_FRONTEND", "noninteractive")
        .stdin(Stdio::null())
        .args(args)
        .arg(package);
    Ok(command)
}

pub(super) fn install_command(package: Package, path: &Path) -> Result<String> {
    let install = match package {
        Package::Arch => "sudo pacman -U",
        Package::Deb => "sudo apt install",
        Package::Rpm => "sudo dnf install",
        Package::App(_) => anyhow::bail!("Expected a system package"),
    };
    ensure!(path.is_absolute(), "Expected an absolute package path");
    let path = path.to_str().context("Invalid package path")?;
    ensure!(
        !path.chars().any(char::is_control),
        "Unsupported cache directory name"
    );
    let quoted = path.replace('\'', "'\\''");
    Ok(format!("{install} '{quoted}'"))
}

pub(super) fn save_package(update: &Update, reader: impl Read, dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    update.verify(reader, &mut tmp)?;
    tmp.as_file().sync_all()?;
    let path = dir.join(update.package.asset(&update.version));
    tmp.persist(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::super::{select, tests::release};
    use super::*;
    use flate2::{Compression, write::GzEncoder};
    use semver::Version;
    use tar::{Builder, EntryType, Header};

    #[test]
    fn system_package_requires_a_known_install_and_distribution() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let system = root.join("usr/bin/ember-ide");
        let portable = root.join("home/user/.local/bin/ember-ide");
        let marker = root.join("usr/share/applications/us.clung.ember.ide.desktop");
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::create_dir_all(marker.parent().unwrap()).unwrap();
        fs::write(root.join("etc/fedora-release"), "").unwrap();
        assert!(system_package(&system, root).is_none());
        fs::write(marker, "").unwrap();
        assert!(system_package(&portable, root).is_none());
        assert!(matches!(system_package(&system, root), Some(Package::Rpm)));
        fs::remove_file(root.join("etc/fedora-release")).unwrap();
        assert!(system_package(&system, root).is_none());
        fs::write(root.join("etc/debian_version"), "").unwrap();
        assert!(matches!(system_package(&system, root), Some(Package::Deb)));
        fs::write(root.join("etc/arch-release"), "").unwrap();
        assert!(matches!(system_package(&system, root), Some(Package::Arch)));
    }

    #[test]
    fn linux_packages_select_their_own_release_asset() {
        let latest = Version::new(1, 0, 0);
        let items = [
            release("ide-v1.3.0", "ember-ide-1.3.0-1-x86_64.pkg.tar.zst"),
            release("ide-v1.4.0", "Ember-linux-x64.tar.gz"),
            release("ide-v1.5.0", "ember-ide-1.4.0-1-x86_64.pkg.tar.zst"),
            release("ide-v1.6.0", "ember-ide_1.6.0-1_amd64.deb"),
            release("ide-v1.7.0", "ember-ide_1.7.0-1_arm64.deb"),
            release("ide-v1.8.0", "Ember-linux-x64.zip"),
            release("ide-v1.9.0", "ember-ide-1.9.0-1.x86_64.rpm"),
            release("ide-v1.10.0", "ember-ide-1.10.0-1.aarch64.rpm"),
        ];
        let arch = select(&items, Package::Arch, &latest).unwrap().unwrap();
        assert!(
            arch.url
                .ends_with("/ide-v1.3.0/ember-ide-1.3.0-1-x86_64.pkg.tar.zst")
        );
        assert_eq!(
            select(&items, PORTABLE, &latest).unwrap().unwrap().version,
            "1.4.0"
        );
        let cache = tempfile::tempdir().unwrap();
        assert!(save_package(&arch, &b"ox"[..], cache.path()).is_err());
        assert_eq!(cache.path().read_dir().unwrap().count(), 0);
        let path = save_package(&arch, &b"ok"[..], cache.path()).unwrap();
        assert_eq!(
            path.file_name().unwrap(),
            "ember-ide-1.3.0-1-x86_64.pkg.tar.zst"
        );
        assert_eq!(fs::read(path).unwrap(), b"ok");
        let deb = select(&items, Package::Deb, &latest).unwrap().unwrap();
        assert!(deb.url.ends_with("/ide-v1.6.0/ember-ide_1.6.0-1_amd64.deb"));
        let path = save_package(&deb, &b"ok"[..], cache.path()).unwrap();
        assert_eq!(path.file_name().unwrap(), "ember-ide_1.6.0-1_amd64.deb");
        assert!(save_package(&deb, &b"wrong"[..], cache.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), b"ok");
        let rpm = select(&items, Package::Rpm, &latest).unwrap().unwrap();
        assert!(
            rpm.url
                .ends_with("/ide-v1.9.0/ember-ide-1.9.0-1.x86_64.rpm")
        );
        let path = save_package(&rpm, &b"ok"[..], cache.path()).unwrap();
        assert_eq!(path.file_name().unwrap(), "ember-ide-1.9.0-1.x86_64.rpm");
        assert!(save_package(&rpm, &b"ox"[..], cache.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), b"ok");
    }

    #[test]
    fn authorization_passes_only_the_version_and_rejects_changed_files() {
        let name = "ember-ide-1.3.0-1-x86_64.pkg.tar.zst";
        let update = select(
            &[release("ide-v1.3.0", name)],
            Package::Arch,
            &Version::new(1, 0, 0),
        )
        .unwrap()
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = save_package(&update, &b"ok"[..], dir.path()).unwrap();
        let cmd = authorization(&update, &path).unwrap();
        assert_eq!(cmd.get_program(), "/usr/bin/pkexec");
        assert!(cmd.get_args().eq([
            "--disable-internal-agent",
            "/usr/bin/ember-ide",
            "--install-system-update",
            "1.3.0"
        ]));
        fs::write(&path, b"ox").unwrap();
        assert!(authorization(&update, &path).is_err());
        assert!(authorization_result(Some(0)).is_ok());
        assert!(
            authorization_result(Some(126))
                .unwrap_err()
                .to_string()
                .contains("canceled")
        );
        for code in [Some(127), Some(1), None] {
            assert!(authorization_result(code).is_err());
        }
    }

    #[test]
    fn privileged_stage_requires_matching_release_and_verified_bytes() {
        for (package, manager, args) in [
            (Package::Arch, "/usr/bin/pacman", "-U --noconfirm"),
            (
                Package::Deb,
                "/usr/bin/apt-get",
                "-y --no-remove --no-install-recommends install",
            ),
            (Package::Rpm, "/usr/bin/dnf", "-y install"),
        ] {
            let name = package.asset("1.3.0");
            let update = select(
                &[release("ide-v1.3.0", &name)],
                package,
                &Version::new(1, 0, 0),
            )
            .unwrap()
            .unwrap();
            let dir = tempfile::tempdir().unwrap();
            let prepare = |v: &str, bytes: &[u8]| verified_install(&update, v, bytes, dir.path());
            assert!(prepare("1.2.0", b"ok").is_err());
            assert!(prepare("1.3.0", b"ox").is_err());
            assert_eq!(dir.path().read_dir().unwrap().count(), 0);
            let cmd = prepare("1.3.0", b"ok").unwrap();
            assert_eq!(cmd.get_program(), manager);
            let path = dir.path().join(name);
            assert!(
                cmd.get_args().eq(args
                    .split_whitespace()
                    .map(std::ffi::OsStr::new)
                    .chain([path.as_os_str()]))
            );
            assert_eq!(fs::read(path).unwrap(), b"ok");
        }
    }

    #[test]
    fn manual_package_commands_quote_paths() {
        let path = Path::new("/cache/user's files/ember");
        for (package, cmd) in [
            (Package::Arch, "sudo pacman -U"),
            (Package::Deb, "sudo apt install"),
            (Package::Rpm, "sudo dnf install"),
        ] {
            let command = install_command(package, path).unwrap();
            assert_eq!(command, format!(r#"{cmd} '/cache/user'\''s files/ember'"#));
            assert!(install_command(package, Path::new("/cache/\n")).is_err());
            assert!(install_command(package, Path::new("relative")).is_err());
        }
        assert!(install_command(PORTABLE, path).is_err());
    }

    #[test]
    fn cannot_rewrite_system_or_shared_installations() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(BIN);
        fs::write(&exe, b"old").unwrap();
        let uid = exe.metadata().unwrap().uid();
        assert!(check_destination(&exe, dir.path(), 0).is_err());
        assert!(check_destination(&exe, dir.path(), uid + 1).is_err());
        if uid != 0 {
            assert!(check_destination(&exe, Path::new("/usr/bin"), uid).is_err());
            assert!(check_destination(&exe, dir.path(), uid).is_ok());
            fs::set_permissions(&exe, Permissions::from_mode(0o777)).unwrap();
            assert!(check_destination(&exe, dir.path(), uid).is_err());
        }
    }

    #[test]
    fn replace_only_valid_elf_and_keep_old_inode() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join(BIN);
        let path = dir.path().join("download.tar.gz");
        fs::write(&exe, b"previous").unwrap();
        let mut running = File::open(&exe).unwrap();
        let write = |content: &[u8], names: &[(&str, EntryType)]| {
            let mut archive = Builder::new(GzEncoder::new(
                File::create(&path).unwrap(),
                Compression::fast(),
            ));
            for &(name, kind) in names {
                let mut header = Header::new_gnu();
                header.set_entry_type(kind);
                header.set_size(content.len() as u64);
                header.set_mode(0o755);
                archive.append_data(&mut header, name, content).unwrap();
            }
            archive.into_inner().unwrap().finish().unwrap();
        };
        let binary = ("ember-ide/ember-ide", EntryType::Regular);
        let other = ("ember-ide/README.md", EntryType::Regular);
        write(&[0; 80], &[binary]);
        assert!(unpack(&path, &exe).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"previous");
        let mut bytes = vec![0; 128];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16] = 3;
        bytes[18] = 62;
        for invalid in [
            vec![other],
            vec![binary, binary],
            vec![(binary.0, EntryType::Symlink)],
        ] {
            write(&bytes, &invalid);
            assert!(unpack(&path, &exe).is_err());
            assert_eq!(fs::read(&exe).unwrap(), b"previous");
        }
        write(&bytes, &[other, binary]);
        let mut broken = fs::read(&path).unwrap();
        *broken.last_mut().unwrap() ^= 1;
        fs::write(&path, broken).unwrap();
        assert!(unpack(&path, &exe).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"previous");
        write(&bytes, &[other, binary]);
        unpack(&path, &exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), bytes);
        assert!(!dir.path().join("README.md").exists());
        assert!(!dir.path().join("ember-ide/README.md").exists());
        assert_eq!(exe.metadata().unwrap().mode() & 0o777, 0o755);
        let mut old = String::new();
        running.read_to_string(&mut old).unwrap();
        assert_eq!(old, "previous");
    }
}
