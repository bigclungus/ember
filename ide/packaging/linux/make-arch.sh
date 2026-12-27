#!/usr/bin/env bash
# Run as a regular user on Arch. The checksum binds the package to the tested tarball.
set -euo pipefail
dir=$(cd "$(dirname "$0")" && pwd)
dest=$(cd "${1:-ide/target/dist}" && pwd)
version=${IDE_VERSION:?Set IDE_VERSION to the three-part version of the Linux binary}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
cp "$dest/Ember-linux-x64.tar.gz" "$stage/"
cd "$stage"
sha=$(sha256sum Ember-linux-x64.tar.gz | cut -d ' ' -f1)
sed -e "s/@VERSION@/$version/" -e "s/@SHA256@/$sha/" "$dir/PKGBUILD.in" > PKGBUILD
PKGDEST="$stage" PKGEXT='.pkg.tar.zst' makepkg --nodeps --cleanbuild --noconfirm
pkg="ember-ide-$version-1-x86_64.pkg.tar.zst"
pacman -Qip "$pkg"
pacman -Qlp "$pkg"
mv "$pkg" "$dest/"
