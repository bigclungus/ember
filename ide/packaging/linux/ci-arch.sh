#!/usr/bin/env bash
# Run only inside the disposable Arch CI container.
set -euo pipefail
pacman -Syu --needed --noconfirm vulkan-swrast desktop-file-utils
useradd -m builder
install -m644 /out/Ember-linux-x64.zip /home/builder/
cd /home/builder
runuser -u builder -- env IDE_VERSION="$IDE_VERSION" bash /packaging/make-arch.sh .
pkg="ember-ide-$IDE_VERSION-1-x86_64.pkg.tar.zst"
pacman -U --noconfirm "./$pkg"
desktop-file-validate /usr/share/applications/us.clung.ember.ide.desktop
[[ $(runuser -u builder -- /usr/bin/ember-ide --version) == "ember-ide $IDE_VERSION" ]]
install -m644 "$pkg" /out/
