# Ember IDE on Linux

Use the x86-64 build on an X11 or Wayland desktop. The portable ZIP is built on Ubuntu 24.04 and tested for packaging on Arch Linux. It needs a recent glibc, a working Vulkan graphics driver and the system libraries below. You do not need Rust or Node to run it.

## Install or update in one command

Run as your desktop user. The [installer](packaging/linux/install-linux.sh) downloads the matching package into a temporary directory, checks its SHA-256 before installing, and removes the temporary files when done.

```sh
curl -fsSL https://github.com/bigclungus/ember/releases/latest/download/install-linux.sh | bash
```

On Arch the script uses **Option 2**. Only pacman needs elevated privileges. Review its prompt to confirm the transaction. Other distributions use **Option 1** and need `unzip`. To keep an existing per-user installation on Arch, use the in-app updater instead.

## Download

Get the portable ZIP or Arch package from [the latest GitHub Release](https://github.com/bigclungus/ember/releases/latest). Development builds are available in [Actions](https://github.com/bigclungus/ember/actions/workflows/ide.yml) under **Ember-linux-x64**. Extract the Actions archive once to find the ZIP and package. Choose one installation method. Check a downloaded release file from the same directory as SHA256SUMS with `sha256sum --check --ignore-missing SHA256SUMS`.

## Option 1. Per-user install with in-app updates

On Arch, update the system and install dependencies. Select your installed GPU's Vulkan driver if prompted.

```sh
sudo pacman -Syu --needed unzip alsa-lib curl fontconfig freetype2 libx11 libxcb libxkbcommon libxkbcommon-x11 ttf-dejavu vulkan-icd-loader vulkan-driver wayland xdg-desktop-portal xdg-utils
unzip Ember-linux-x64.zip
cd ember-ide
bash install-user.sh
"$HOME/.local/bin/ember-ide" --version
"$HOME/.local/bin/ember-ide"
```

Run the installer as your normal desktop user. It installs the executable to `~/.local/bin` and a menu entry and icon under `$XDG_DATA_HOME` (normally `~/.local/share`). You can also leave the extracted folder intact and run `./ember-ide` directly. The launcher accepts a project folder or a workspace ZIP.

Ember checks for stable GitHub releases on startup. To check manually, use **F1 → Check for updates**. Click **Install** to verify the ZIP against GitHub's asset digest, check the executable and atomically replace the binary. Save and reopen Ember. The program and its directory must belong to you and be writable only by you. System and source builds are protected. Only the executable is replaced. To refresh the icon, launcher or instructions, rerun the installer from a newer ZIP.

To uninstall the per-user installation, close Ember and remove the three installed files. This preserves your workspaces.

```sh
share="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -- "$HOME/.local/bin/ember-ide" "$share/applications/us.clung.ember.ide.desktop" "$share/icons/hicolor/scalable/apps/us.clung.ember.ide.svg"
```

## Option 2. System-wide Arch package

From the download directory, substitute the exact filename you downloaded. Install only from a trusted build. These are local packages without a separate Arch signing key.

```sh
sudo pacman -Syu
sudo pacman -U ./ember-ide-0.1.5-1-x86_64.pkg.tar.zst
ember-ide --version
ember-ide
```

The package owns `/usr/bin/ember-ide`, the **Ember IDE** menu entry, icon and this guide. For an update, click **Download Arch package** in Ember. It verifies the new package and saves it under the user's cache directory. Click **Copy pacman command**, review it in a terminal, and run it to install with [pacman](https://man.archlinux.org/man/pacman.8.en). Then reopen Ember. The IDE never runs as root. There is no custom repository or AUR dependency. Ordinary system upgrades alone will not fetch new Ember packages. Use `sudo pacman -R ember-ide` to uninstall.

## Verify the desktop setup

* Use **F1 → Open Starter workspace**, then press **F5**. **Devices** should show “Hello, Ember!” with GPIO pin 0 lit. Hardware audio starts muted. To use the speaker with PipeWire, install `pipewire-alsa` if needed.
* If file dialogs are missing, install your desktop's [portal backend](https://wiki.archlinux.org/title/XDG_Desktop_Portal) with file chooser support, such as `xdg-desktop-portal-gtk` or `xdg-desktop-portal-kde`, and log in again.
* For graphics startup errors, check `vulkaninfo --summary` from `vulkan-tools` and your [Vulkan driver](https://wiki.archlinux.org/title/Vulkan). For example, AMD uses `vulkan-radeon` and Intel uses `vulkan-intel`. Use `vulkan-swrast` only for software rendering tests.
* For an Ubuntu 24.04 desktop, the corresponding packages include `libasound2t64 libfontconfig1 libfreetype6 libx11-6 libxcb1 libxkbcommon0 libxkbcommon-x11-0 libwayland-client0 libvulkan1 fonts-dejavu-core curl xdg-desktop-portal xdg-utils unzip`.

## Build and package on Arch

Install the runtime dependencies above, a Vulkan driver and the following tools. If Rust is already installed with rustup, keep that toolchain. Use Node 24 or newer and the pnpm version in package.json. With a checkout of the [Ember repository](https://github.com/bigclungus/ember/tree/native-ide), run from its root as your regular user.

```sh
sudo pacman -S --needed base-devel git rustup nodejs pnpm zip desktop-file-utils
rustup default stable
pnpm install --frozen-lockfile
# Optional reference data for standard library completion and navigation
git clone --depth 1 https://github.com/Centronias/ember-std.git build/ember-std
cargo build --release --locked --manifest-path ide/Cargo.toml
cargo test --release --locked --manifest-path ide/Cargo.toml --features ui-tests
bash ide/packaging/linux/package.sh
IDE_VERSION=$(ide/target/release/ember-ide --version | cut -d ' ' -f2) bash ide/packaging/linux/make-arch.sh
```

Both files land in `ide/target/dist/`. The build uses a temporary PKGBUILD with the ZIP's SHA-256. The [makepkg](https://man.archlinux.org/man/makepkg.8.en) step only repackages the tested binary. Pacman checks runtime dependencies at installation.
