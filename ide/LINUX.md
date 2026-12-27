# Ember IDE on Linux

Use the x86-64 build on an X11 or Wayland desktop. All four downloads use the same binary built on Ubuntu 24.04. It needs a recent glibc, a working Vulkan graphics driver and the system libraries below. You do not need Rust or Node to run it.

## Install or update in one command

Run as your desktop user. The [installer](packaging/linux/install-linux.sh) downloads the matching package into a temporary directory, checks its SHA-256 before installing, and removes the temporary files when done.

```sh
curl -fsSL https://github.com/bigclungus/ember/releases/latest/download/install-linux.sh | bash
```

The installer uses **Option 2** on Arch. It selects apt on Debian and Ubuntu or dnf on Fedora for fresh installs. Review the package manager prompt in your terminal. Other distributions use **Option 1** with `tar` and `gzip`. On Debian, Ubuntu and Fedora an existing executable in `~/.local/bin` keeps the per-user install path. To keep using a per-user install on Arch, update it inside Ember.

## Download

Choose one file from [GitHub Releases](https://github.com/bigclungus/ember/releases/latest). For [Actions builds](https://github.com/bigclungus/ember/actions/workflows/ide.yml), download the matching artifact and extract its outer archive. Check a release file from the same directory as SHA256SUMS with `sha256sum --check --ignore-missing SHA256SUMS`.

| Installation | Release file | Actions artifact |
| --- | --- | --- |
| Per-user or portable | [Ember-linux-x64.tar.gz](https://github.com/bigclungus/ember/releases/latest/download/Ember-linux-x64.tar.gz) | Ember-linux-x64-tar-gz |
| Arch | `.pkg.tar.zst` | Ember-linux-x64-arch |
| Debian 13 or Ubuntu 24.04 | `.deb` | Ember-linux-x64-deb |
| Fedora | `.rpm` | Ember-linux-x64-rpm |

Portable versions through 0.1.5 can use the compatibility ZIP published for 0.1.6 through **Check for updates**. Reopen the IDE and check again for later versions. New installs should use the tarball or a system package.

## Option 1. Per-user install with in-app updates

On Arch, update the system and install dependencies. Select your installed GPU's Vulkan driver if prompted.

```sh
sudo pacman -Syu --needed tar gzip alsa-lib curl fontconfig freetype2 libx11 libxcb libxkbcommon libxkbcommon-x11 ttf-dejavu vulkan-icd-loader vulkan-driver wayland xdg-desktop-portal xdg-utils
tar -xzf Ember-linux-x64.tar.gz
cd ember-ide
bash install-user.sh
"$HOME/.local/bin/ember-ide" --version
"$HOME/.local/bin/ember-ide"
```

Run the installer as your normal desktop user. It installs the executable to `~/.local/bin` and a menu entry and icon under `$XDG_DATA_HOME` (normally `~/.local/share`). You can also leave the extracted folder intact and run `./ember-ide` directly. The launcher accepts a project folder or a workspace ZIP.

Ember checks for stable GitHub releases on startup. To check manually, use **F1 → Check for updates**. Choose **Update to…** and confirm **Save, update and restart**. Ember verifies the tarball against the GitHub asset digest, checks the executable, replaces it atomically and reopens your workspace. The program and its directory must belong to you and be writable only by you. System and source builds are protected. Only the executable is replaced. To refresh the icon, launcher or instructions, rerun the installer from a newer tarball.

To uninstall the per-user installation, close Ember and remove the three installed files. This preserves your workspaces.

```sh
share="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -- "$HOME/.local/bin/ember-ide" "$share/applications/us.clung.ember.ide.desktop" "$share/icons/hicolor/scalable/apps/us.clung.ember.ide.svg"
```

## Option 2. System-wide Arch package

From the download directory, substitute the exact filename you downloaded. Install only from a trusted build. These are local packages without a separate Arch signing key.

```sh
sudo pacman -Syu
sudo pacman -U ./ember-ide-0.1.8-1-x86_64.pkg.tar.zst
ember-ide --version
ember-ide
```

The package owns `/usr/bin/ember-ide`, the **Ember IDE** menu entry, icon and this guide. Use the system package update steps below. There is no custom repository or AUR dependency. Ordinary system upgrades alone will not fetch new Ember packages. Use `sudo pacman -R ember-ide` to uninstall.

## Option 3. Debian, Ubuntu or Fedora

Run the command for your distribution in the download directory. Substitute the exact package filename. The files are local packages without a separate package signing key. Check the release checksum first.

```sh
# Debian or Ubuntu
sudo apt install ./ember-ide_0.1.8-1_amd64.deb

# Fedora
sudo dnf install ./ember-ide-0.1.8-1.x86_64.rpm
```

Open Ember IDE from the app menu or run `ember-ide`. Use the system package update steps below. These local packages do not add a system repository. Use `sudo apt remove ember-ide` or `sudo dnf remove ember-ide` to uninstall.

## Update a system package

Starting in 0.1.10, click **Update to…** and confirm **Save, update and restart**. Fork temporary workspaces and end sharing first. Ember verifies the download and checks for new unsaved changes before exiting. Approve the system prompt to install the package. A separate helper runs with administrator permissions, verifies the release and package again and calls your package manager. The editor reopens as your desktop user.

This needs `pkexec` and a working desktop polkit authentication agent. If authorization is canceled or installation fails, Ember reopens with the error in Output. Where available you can use **Copy install command** to review the fallback command in a terminal. Earlier versions need their existing manual installation and restart steps once to get the new updater.

## Verify the desktop setup

* Use **F1 → Open Starter workspace**, then press **F5**. **Devices** should show “Hello, Ember!” with GPIO pin 0 lit. Hardware audio starts muted. To use the speaker with PipeWire, install `pipewire-alsa` if needed.
* If file dialogs are missing, install your desktop's [portal backend](https://wiki.archlinux.org/title/XDG_Desktop_Portal) with file chooser support, such as `xdg-desktop-portal-gtk` or `xdg-desktop-portal-kde`, and log in again.
* For graphics startup errors, check `vulkaninfo --summary` from `vulkan-tools` and your [Vulkan driver](https://wiki.archlinux.org/title/Vulkan). For example, AMD uses `vulkan-radeon` and Intel uses `vulkan-intel`. Use `vulkan-swrast` only for software rendering tests.
* For an Ubuntu 24.04 desktop, the corresponding packages include `libasound2t64 libfontconfig1 libfreetype6 libx11-6 libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 fonts-dejavu-core curl xdg-desktop-portal xdg-utils tar gzip`.

## Build and package on Arch

Install the runtime dependencies above, a Vulkan driver and the following tools. If Rust is already installed with rustup, keep that toolchain. Use Node 24 or newer and the pnpm version in package.json. With a checkout of the [Ember repository](https://github.com/bigclungus/ember/tree/main), run from its root as your regular user.

```sh
sudo pacman -S --needed base-devel git rustup nodejs pnpm tar gzip desktop-file-utils
rustup default stable
pnpm install --frozen-lockfile
# Optional reference data for standard library completion and navigation
git clone --depth 1 https://github.com/Centronias/ember-std.git build/ember-std
cargo build --release --locked --manifest-path ide/Cargo.toml
cargo test --release --locked --manifest-path ide/Cargo.toml --features ui-tests
bash ide/packaging/linux/package.sh
IDE_VERSION=$(ide/target/release/ember-ide --version | cut -d ' ' -f2) bash ide/packaging/linux/make-arch.sh
```

Both files land in `ide/target/dist/`. The build uses a temporary PKGBUILD with the tarball’s SHA-256. The [makepkg](https://man.archlinux.org/man/makepkg.8.en) step only repackages the tested binary. Pacman checks runtime dependencies at installation.
