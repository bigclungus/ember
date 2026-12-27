#!/usr/bin/env bash
# Repackage the tested portable build on an amd64 Debian or Ubuntu host.
set -euo pipefail
umask 022
dest=$(cd "${1:-ide/target/dist}" && pwd)
version=${IDE_VERSION:?Set IDE_VERSION to the three-part version of the Linux binary}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $(uname -m) == x86_64 ]]
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
tar -xzf "$dest/Ember-linux-x64.tar.gz" -C "$stage"
cd "$stage/ember-ide"
[[ $(./ember-ide --version) == "ember-ide $version" ]]

root="$stage/pkg"
install -Dm755 ember-ide "$root/usr/bin/ember-ide"
install -Dm644 us.clung.ember.ide.desktop "$root/usr/share/applications/us.clung.ember.ide.desktop"
install -Dm644 us.clung.ember.ide.svg "$root/usr/share/icons/hicolor/scalable/apps/us.clung.ember.ide.svg"
install -Dm644 README.md "$root/usr/share/doc/ember-ide/README.md"
cd "$root"
mkdir DEBIAN
find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum > DEBIAN/md5sums
cat > DEBIAN/control <<EOF
Package: ember-ide
Version: $version-1
Architecture: amd64
Section: devel
Priority: optional
Maintainer: Ember IDE contributors <bigclungus@users.noreply.github.com>
Homepage: https://github.com/bigclungus/ember
Installed-Size: $(du -sk usr | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libasound2t64 | libasound2, libxcb1, libxkbcommon0,
 libxkbcommon-x11-0, libx11-6, libwayland-client0, libvulkan1, libfontconfig1,
 libfreetype6, fonts-dejavu-core, curl, xdg-utils, xdg-desktop-portal
Recommends: mesa-vulkan-drivers | vulkan-icd, xdg-desktop-portal-gtk | xdg-desktop-portal-backend
Description: Native EmberCPU development environment and hardware simulator
 Write, build and debug Ember programs and assembly, inspect CPU state
 and simulate peripherals on an X11 or Wayland desktop.
EOF

pkg="ember-ide_${version}-1_amd64.deb"
dpkg-deb --root-owner-group -Zxz -z3 --build "$root" "$stage/$pkg"
dpkg-deb --info "$stage/$pkg"
dpkg-deb --contents "$stage/$pkg"
mv "$stage/$pkg" "$dest/"
