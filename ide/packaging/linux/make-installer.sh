#!/usr/bin/env bash
# Run after building and testing all four Linux packages.
set -euo pipefail
dir=$(cd "$(dirname "$0")" && pwd)
version=${IDE_VERSION:?Set IDE_VERSION}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
cd "${1:-out}"
arch=$(sha256sum "ember-ide-$version-1-x86_64.pkg.tar.zst")
linux=$(sha256sum Ember-linux-x64.tar.gz)
deb=$(sha256sum "ember-ide_${version}-1_amd64.deb")
rpm=$(sha256sum "ember-ide-$version-1.x86_64.rpm")
sed -e "s/@VERSION@/$version/" -e "s/@ARCH_SHA256@/${arch%% *}/" -e "s/@LINUX_SHA256@/${linux%% *}/" \
  -e "s/@DEB_SHA256@/${deb%% *}/" -e "s/@RPM_SHA256@/${rpm%% *}/" \
  "$dir/install-linux.sh" > install-linux.sh
bash -n install-linux.sh
