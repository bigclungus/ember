#!/usr/bin/env bash
# Run after building the Linux ZIP and the matching Arch package.
set -euo pipefail
dir=$(cd "$(dirname "$0")" && pwd)
version=${IDE_VERSION:?Set IDE_VERSION}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
cd "${1:-out}"
arch=$(sha256sum "ember-ide-$version-1-x86_64.pkg.tar.zst")
linux=$(sha256sum Ember-linux-x64.zip)
sed -e "s/@VERSION@/$version/" -e "s/@ARCH_SHA256@/${arch%% *}/" -e "s/@LINUX_SHA256@/${linux%% *}/" \
  "$dir/install-linux.sh" > install-linux.sh
bash -n install-linux.sh
