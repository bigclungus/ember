#!/usr/bin/env bash
# The release build pins each package to its version and SHA-256.
# Keep installation inside the function so a partial download cannot start it.
install_ember() (
  set -euo pipefail
  [[ $(uname -sm) == "Linux x86_64" ]] || { echo "Ember requires x86-64 Linux." >&2; exit 1; }
  local version='@VERSION@' file hash work
  local -a elevate=() manager=()
  if [[ -f /etc/arch-release ]]; then
    file="ember-ide-$version-1-x86_64.pkg.tar.zst"
    hash='@ARCH_SHA256@'
    manager=(pacman -U --needed)
  elif [[ -f /etc/debian_version && ! -x "$HOME/.local/bin/ember-ide" ]] && command -v apt >/dev/null; then
    file="ember-ide_${version}-1_amd64.deb"
    hash='@DEB_SHA256@'
    manager=(apt install)
  elif [[ -f /etc/fedora-release && ! -x "$HOME/.local/bin/ember-ide" ]] && command -v dnf >/dev/null; then
    file="ember-ide-$version-1.x86_64.rpm"
    hash='@RPM_SHA256@'
    manager=(dnf install)
  else
    file=Ember-linux-x64.tar.gz
    hash='@LINUX_SHA256@'
    (( EUID )) || { echo "Run the portable installer as your desktop user." >&2; exit 1; }
    command -v tar >/dev/null && command -v gzip >/dev/null || {
      echo "Install tar and gzip first." >&2
      exit 1
    }
  fi
  if (( ${#manager[@]} )); then
    if (( EUID )); then elevate=(sudo); fi
    command -v "${manager[0]}" >/dev/null || { echo "Missing ${manager[0]}." >&2; exit 1; }
    if (( EUID )) && ! command -v sudo >/dev/null; then
      echo "Install sudo or use the manual installation instructions." >&2
      exit 1
    fi
    if [[ -x "$HOME/.local/bin/ember-ide" ]]; then
      echo "A per-user copy in ~/.local/bin may take precedence over /usr/bin/ember-ide." >&2
    fi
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
  if (( ${#manager[@]} )); then
    # Leave confirmation to the user even when the script arrives over stdin.
    "${elevate[@]}" "${manager[@]}" "./$file" </dev/tty
  else
    tar -xzf "$file"
    bash ember-ide/install-user.sh
  fi
)

install_ember
