//! Linux keeps user installations and pacman-managed files separate.
use super::{Installed, Package, Update};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File, Permissions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const PORTABLE: Package = Package::App("Ember-linux-x64.zip");
const BIN: &str = "ember-ide";
const MAX_ELF: u64 = 512 * 1024 * 1024;

pub(super) fn package() -> Result<Package> {
    let exe = std::env::current_exe()?;
    if exe == Path::new("/usr/bin/ember-ide")
        && Path::new("/usr/share/doc/ember-ide/README.md").is_file()
        && Path::new("/etc/arch-release").exists()
    {
        return Ok(Package::Arch);
    }
    portable(&exe)?;
    Ok(PORTABLE)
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
        "For in-app updates use the Linux ZIP or install-user.sh as your desktop user"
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
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let file = archive.by_name("ember-ide/ember-ide")?;
    let size = file.size();
    ensure!(
        file.is_file() && !file.is_symlink() && (64..=MAX_ELF).contains(&size),
        "Invalid Linux executable"
    );
    let mut payload = file.take(size + 1);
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
    staged.persist(exe)?;
    Ok(())
}

pub(super) fn download(update: &Update, reader: impl Read) -> Result<Installed> {
    let root = directories::ProjectDirs::from("us", "Clungus", "Ember")
        .context("Missing cache directory")?;
    let dir = root.cache_dir().join("updates");
    let path = save_package(update, reader, &dir)?;
    let path = path.to_str().context("Invalid package path")?;
    ensure!(
        !path.chars().any(char::is_control),
        "Unsupported cache directory name"
    );
    let quoted = path.replace('\'', "'\\''");
    Ok(Installed::Pacman(format!("sudo pacman -U '{quoted}'")))
}

fn save_package(update: &Update, reader: impl Read, dir: &Path) -> Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    update.verify(reader, &mut tmp)?;
    tmp.as_file().sync_all()?;
    let path = dir.join(Package::Arch.asset(&update.version));
    tmp.persist(&path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::super::{select, tests::release};
    use super::*;
    use semver::Version;
    use std::io::Write;
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[test]
    fn arch_and_zip_select_their_own_release_asset() {
        let latest = Version::new(1, 0, 0);
        let items = [
            release("ide-v1.3.0", "ember-ide-1.3.0-1-x86_64.pkg.tar.zst"),
            release("ide-v1.4.0", "Ember-linux-x64.zip"),
            release("ide-v1.5.0", "ember-ide-1.4.0-1-x86_64.pkg.tar.zst"),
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
        let path = dir.path().join("download.zip");
        fs::write(&exe, b"previous").unwrap();
        let mut running = File::open(&exe).unwrap();
        let write = |content: &[u8]| {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            zip.start_file("ember-ide/ember-ide", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(content).unwrap();
            zip.finish().unwrap();
        };
        write(&[0; 80]);
        assert!(unpack(&path, &exe).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"previous");
        let mut bytes = vec![0; 128];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        bytes[16] = 3;
        bytes[18] = 62;
        write(&bytes);
        unpack(&path, &exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), bytes);
        assert_eq!(exe.metadata().unwrap().mode() & 0o777, 0o755);
        let mut old = String::new();
        running.read_to_string(&mut old).unwrap();
        assert_eq!(old, "previous");
    }
}
