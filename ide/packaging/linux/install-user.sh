#!/usr/bin/env bash
# Install a portable release in this user's home, without pacman or root.
set -euo pipefail
umask 022
cd -- "$(dirname -- "$0")"
[[ $EUID != 0 ]] || { echo "Run this installer as your desktop user." >&2; exit 1; }
bin="$HOME/.local/bin"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
id=us.clung.ember.ide
exe="$bin/ember-ide"
if [[ $HOME != /* || $HOME == *[^a-zA-Z0-9_./\ -]* || $share != /* ]]; then
  echo "Use an absolute home directory with letters, digits, spaces, dots, underscores or hyphens, or run ./ember-ide directly." >&2
  exit 1
fi
if [[ -e $exe || -L $exe ]]; then
  if [[ ! -f $exe || -L $exe || ! -O $exe ]] || ! grep -Fqx "Exec=\"$exe\" %f" "$share/applications/$id.desktop"; then
    echo "Refusing to overwrite another installation at $exe" >&2
    exit 1
  fi
fi
mkdir -p "$bin" "$share/applications" "$share/icons/hicolor/scalable/apps"
tmp=$(mktemp "$bin/.ember-ide.XXXXXX")
trap 'rm -f -- "$tmp"' EXIT
install -m755 ember-ide "$tmp"
install -m644 "$id.svg" "$share/icons/hicolor/scalable/apps/$id.svg"
# Desktop files use their own quoting rules. No shell is involved on launch.
sed "s|^Exec=.*|Exec=\"$exe\" %f|" "$id.desktop" >"$share/applications/$id.desktop"
mv -T -- "$tmp" "$exe"
if command -v update-desktop-database >/dev/null; then
  update-desktop-database "$share/applications" || true
fi
printf 'Installed Ember IDE. Launch it from your application menu or run "%s"\n' "$exe"
