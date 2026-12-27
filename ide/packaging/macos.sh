#!/usr/bin/env bash
# Run from the repo root. Only tagged release jobs have access to signing material.
set -euo pipefail

case "$PLATFORM" in
  macos-arm64) arch=arm64 ;;
  macos-x64) arch=x86_64 ;;
  *) exit 1 ;;
esac

stage=$(mktemp -d)
app="$stage/Ember.app"
zip="out/Ember-$PLATFORM.zip"
cleanup() {
  if [[ -e "$stage/signing.keychain-db" ]]; then
    security delete-keychain "$stage/signing.keychain-db"
  fi
  rm -rf "$stage"
}
trap cleanup EXIT

mkdir -p out "$app/Contents/MacOS"
install -m 755 ide/target/release/ember-ide "$app/Contents/MacOS/ember-ide"
lipo "$app/Contents/MacOS/ember-ide" -verify_arch "$arch"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>ember-ide</string>
  <key>CFBundleIdentifier</key><string>us.clung.ember.ide</string>
  <key>CFBundleName</key><string>Ember</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$IDE_VERSION</string>
  <key>CFBundleShortVersionString</key><string>$IDE_VERSION</string>
  <key>LSMinimumSystemVersion</key><string>$MACOSX_DEPLOYMENT_TARGET</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist"

if [[ -n "${APPLE_P12_BASE64:-}" ]]; then
  keychain="$stage/signing.keychain-db"
  password=$(openssl rand -hex 32)
  printf '%s' "$APPLE_P12_BASE64" | base64 -D > "$stage/identity.p12"
  security create-keychain -p "$password" "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  security import "$stage/identity.p12" -P "$APPLE_P12_PASSWORD" -k "$keychain" -T /usr/bin/codesign
  security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
  identity=$(security find-identity -v -p codesigning "$keychain" | awk '/Developer ID Application:/ {print $2; exit}')
  : "${identity:?No valid Developer ID Application identity found}"
  codesign --force --options runtime --timestamp --sign "$identity" --keychain "$keychain" "$app"
else
  echo '::notice::Using ad hoc signing for this build'
  codesign --force --sign - "$app"
fi

if [[ -n "${APPLE_ID:-}${APPLE_TEAM_ID:-}${APPLE_APP_PASSWORD:-}" ]]; then
  : "${APPLE_P12_BASE64:?}" "${APPLE_ID:?}" "${APPLE_TEAM_ID:?}" "${APPLE_APP_PASSWORD:?}"
  ditto -c -k --keepParent "$app" "$stage/submit.zip"
  xcrun notarytool submit "$stage/submit.zip" --wait --apple-id "$APPLE_ID" \
    --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD"
  xcrun stapler staple "$app"
  xcrun stapler validate "$app"
fi
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" "$zip"
unzip -tq "$zip"
