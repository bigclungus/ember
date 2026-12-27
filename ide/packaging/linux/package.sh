#!/usr/bin/env bash
# Usage from repo root: bash ide/packaging/linux/package.sh [binary] [output directory]
set -euo pipefail
dir=$(cd "$(dirname "$0")" && pwd)
bin=${1:-ide/target/release/ember-ide}
dest=${2:-ide/target/dist}
mkdir -p "$dest"
dest=$(cd "$dest" && pwd)
[[ $(uname -m) == x86_64 && $(uname -s) == Linux ]]
version=$("$bin" --version)
[[ $version =~ ^ember-ide\ [0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ -z ${IDE_VERSION:-} || $version == "ember-ide $IDE_VERSION" ]]
desktop-file-validate "$dir/us.clung.ember.ide.desktop"
stage=$(mktemp -d)
trap 'rm -rf -- "$stage"' EXIT
install -Dm755 "$bin" "$stage/ember-ide/ember-ide"
install -m755 "$dir/install-user.sh" "$stage/ember-ide/"
install -m644 "$dir"/us.clung.ember.ide.{desktop,svg} "$stage/ember-ide/"
install -m644 "$dir/../../LINUX.md" "$stage/ember-ide/README.md"
cd "$stage"
tar -czf Ember-linux-x64.tar.gz ember-ide
tar -xOzf Ember-linux-x64.tar.gz ember-ide/ember-ide | cmp - ember-ide/ember-ide
mv Ember-linux-x64.tar.gz "$dest/"
