#!/usr/bin/env bash
# Run inside a disposable Fedora container with /packaging read-only.
set -euo pipefail
[[ ${IDE_VERSION:?Set IDE_VERSION} =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
dnf install -y --setopt=install_weak_deps=False rpm-build desktop-file-utils diffutils tar gzip
top=$(mktemp -d)
trap 'rm -rf -- "$top"' EXIT
rpmbuild -bb --define "_topdir $top" --define "_sourcedir /out" \
  --define "ember_version $IDE_VERSION" /packaging/ember-ide.spec
pkg="$top/RPMS/x86_64/ember-ide-$IDE_VERSION-1.x86_64.rpm"
dnf install -y --setopt=install_weak_deps=False "$pkg"
echo "Checking installed executable, desktop file and package contents"
tar -xOzf /out/Ember-linux-x64.tar.gz ember-ide/ember-ide | cmp - /usr/bin/ember-ide
desktop-file-validate /usr/share/applications/us.clung.ember.ide.desktop
# Minimal containers may exclude docs from the installed filesystem.
rpm -qpl "$pkg" | grep -Fx /usr/share/doc/ember-ide/README.md
test -s /usr/share/icons/hicolor/scalable/apps/us.clung.ember.ide.svg
[[ $(/usr/bin/ember-ide --version) == "ember-ide $IDE_VERSION" ]]
install -m644 "$pkg" /out/
