#!/usr/bin/env bash
# The release build pins both packages to their version and SHA-256.
# Keep installation inside the function so a partial download cannot start it.
install_ember() (
  set -euo pipefail
  [[ $(uname -sm) == "Linux x86_64" ]] || { echo "Ember requires x86-64 Linux." >&2; exit 1; }
  local version='@VERSION@' file hash work
  local -a elevate=()
  if [[ -f /etc/arch-release ]]; then
    file="ember-ide-$version-1-x86_64.pkg.tar.zst"
    hash='@ARCH_SHA256@'
    if (( EUID )); then elevate=(sudo); fi
    command -v pacman >/dev/null || { echo "This installation requires pacman." >&2; exit 1; }
    if (( EUID )) && ! command -v sudo >/dev/null; then
      echo "Install sudo or use the manual pacman instructions." >&2
      exit 1
    fi
    if [[ -x "$HOME/.local/bin/ember-ide" ]]; then
      echo "A per-user copy in ~/.local/bin may take precedence over /usr/bin/ember-ide." >&2
    fi
  else
    file=Ember-linux-x64.zip
    hash='@LINUX_SHA256@'
    (( EUID )) || { echo "Run the portable installer as your desktop user." >&2; exit 1; }
    command -v unzip >/dev/null || { echo "Install unzip first." >&2; exit 1; }
  fi
  [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ && $hash =~ ^[a-f0-9]{64}$ ]] || {
    echo "Run the published install-linux.sh from GitHub Releases." >&2
    exit 1
  }
  work=$(mktemp -d)
  trap 'rm -rf -- "$work"' EXIT
  cd -- "$work"
  curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 -o "$file" \
    "https://github.com/bigclungus/ember/releases/download/ide-v$version/$file"
  printf '%s  %s\n' "$hash" "$file" | sha256sum --check -
  if [[ $file == *.pkg.tar.zst ]]; then
    # Leave confirmation to the user even when the script arrives over stdin.
    "${elevate[@]}" pacman -U --needed "./$file" </dev/tty
  else
    unzip -q "$file"
    bash ember-ide/install-user.sh
  fi
)

install_ember
