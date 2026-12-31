#!/bin/bash
# Install the Gowin CLI subset of OSS CAD Suite beside Latch's local data.
# Existing Yosys, shell profiles and other toolchains are left alone.
set -euo pipefail
version=20261231
hash=bdf05bf65330cb2023a9be8d4f1e644799e6c1e29e603138a493f43a91ff300f
url=https://github.com/YosysHQ/oss-cad-suite-build/releases/download/2026-12-31/oss-cad-suite-darwin-arm64-$version.tgz
support="${LATCH_HOME:-$HOME/Library/Application Support/Latch}"
dest="$support/Tools"
if [[ "$(uname -sm)" != "Darwin arm64" ]]; then
    echo "This installer targets macOS on Apple Silicon. Set LATCH_TOOLCHAIN to your own installation on other systems." >&2
    exit 1
fi
if [[ -e "$dest" || -L "$dest" ]]; then
    echo "Keeping existing tool installation at $dest"
    exit 0
fi
mkdir -p "$support"
stage="$(mktemp -d "$support/.setup.XXXXXX")"
trap '/bin/rm -rf "$stage"' EXIT
archive="${1:-$stage/suite.tgz}"
if [[ $# -eq 0 ]]; then curl -fLSs --retry 3 -o "$archive" "$url"; fi
echo "$hash  $archive" | shasum -a 256 -c -
mkdir "$stage/tools"
out="$stage/tools"
tar -xzf "$archive" -C "$stage"
cd "$stage/oss-cad-suite"
mkdir -p "$out"/{bin,libexec,Frameworks,lib,share/nextpnr/himbaechel}
cp -R license VERSION README "$out/"
cp -R share/licenses share/manifest.json "$out/share/"
cp -R share/nextpnr/himbaechel/gowin "$out/share/nextpnr/himbaechel/"
cp -R Frameworks/Qt{Gui,Core,Widgets,DBus,OpenGL,OpenGLWidgets}.framework "$out/Frameworks/"
cp libexec/{nextpnr-himbaechel,gowin_pack,python3.11,realpath} "$out/libexec/"
cp lib/lib{python3,boost_,z.,bz2,lzma,zstd,intl,iconv,crypto,ffi,gdbm,ncurses,panel,readline,sqlite3,ssl,expat}*.dylib "$out/lib/"
tar --exclude='*/__pycache__' --exclude='*/test' --exclude='*/tests' --exclude='*/site-packages' -cf - lib/python3.11 | tar -xf - -C "$out"
site=lib/python3.11/site-packages
mkdir -p "$out/$site"
cp -R "$site"/{apycula*,attr*,cattr*,msgpack*,typing_extensions*} "$out/$site/"
# Use absolute, quoted paths even when Application Support contains a space.
cat > "$out/bin/gowin_pack" <<'PACK'
#!/bin/bash
set -eu
base="$(cd "$(dirname "$0")/.." && pwd -P)"
export PYTHONHOME="$base" PYTHONNOUSERSITE=1 PYTHONDONTWRITEBYTECODE=1
unset PYTHONPATH
exec "$base/libexec/python3.11" "$base/libexec/gowin_pack" "$@"
PACK
cat > "$out/bin/nextpnr-himbaechel" <<'PNR'
#!/bin/bash
set -eu
base="$(cd "$(dirname "$0")/.." && pwd -P)"
export PYTHONHOME="$base" PYTHONNOUSERSITE=1 PYTHONDONTWRITEBYTECODE=1 LC_ALL=C
unset PYTHONPATH
exec "$base/libexec/nextpnr-himbaechel" "$@"
PNR
chmod 755 "$out"/bin/*
"$out/bin/nextpnr-himbaechel" --version
"$out/bin/gowin_pack" --help >/dev/null
mv "$out" "$dest"
echo "Installed the Gowin routing and packing tools in $dest"
