#!/usr/bin/env bash
# Run from the repository root. CI selects the signing mode by event and ref.
set -euo pipefail

mode=${1:?Specify developer-id or adhoc}
case "$mode" in
  developer-id)
    : "${APPLE_P12_BASE64:?Missing Developer ID certificate secret}"
    : "${APPLE_P12_PASSWORD:?Missing certificate password secret}"
    ;;
  adhoc) ;;
  *) exit 1 ;;
esac

case "$PLATFORM" in
  macos-arm64) arch=arm64 ;;
  *) exit 1 ;;
esac

stage=$(mktemp -d)
app="$stage/Ember.app"
zip="out/Ember-$PLATFORM.zip"
cleanup() {
  if [[ -s "$stage/keychains" ]]; then
    security list-keychains -d user -s "${previous[@]}" || true
  fi
  if [[ -e "$stage/signing.keychain-db" ]]; then
    security delete-keychain "$stage/signing.keychain-db" || true
  fi
  rm -rf "$stage"
}
trap cleanup EXIT

mkdir -p out "$app/Contents/MacOS" "$app/Contents/Resources" "$stage/Ember.iconset"
for size in 16 32 128 256 512; do
  name="$stage/Ember.iconset/icon_${size}x${size}"
  sips -z "$size" "$size" ide/assets/ember-app.png --out "$name.png" >/dev/null
  sips -z "$((size * 2))" "$((size * 2))" ide/assets/ember-app.png --out "$name@2x.png" >/dev/null
done
iconutil -c icns "$stage/Ember.iconset" -o "$app/Contents/Resources/Ember.icns"
test -s "$app/Contents/Resources/Ember.icns"
install -m 755 ide/target/release/ember-ide "$app/Contents/MacOS/ember-ide"
lipo "$app/Contents/MacOS/ember-ide" -verify_arch "$arch"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleExecutable</key><string>ember-ide</string>
  <key>CFBundleIconFile</key><string>Ember.icns</string>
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

if [[ "$mode" == developer-id ]]; then
  keychain="$stage/signing.keychain-db"
  password=$(openssl rand -hex 32)
  printf '%s' "$APPLE_P12_BASE64" | base64 -D > "$stage/identity.p12"
  # Keep the login keychain in the search list for the Apple intermediates.
  previous=()
  while IFS= read -r path; do
    previous+=("$path")
  done < <(security list-keychains -d user | sed -E 's/^[[:space:]]*"//;s/"$//')
  echo "Preparing temporary signing keychain"
  security create-keychain -p "$password" "$keychain"
  if [[ ${#previous[@]} -gt 0 ]]; then
    printf '%s\n' "${previous[@]}" > "$stage/keychains"
    security list-keychains -d user -s "$keychain" "${previous[@]}"
  else
    security list-keychains -d user -s "$keychain"
  fi
  security set-keychain-settings -lut 3600 "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  echo "Importing PKCS#12 signing identity"
  security import "$stage/identity.p12" -P "$APPLE_P12_PASSWORD" -k "$keychain" -T /usr/bin/codesign -f pkcs12 >/dev/null
  rm -f "$stage/identity.p12"
  unset APPLE_P12_BASE64 APPLE_P12_PASSWORD
  identity=$(security find-identity -v -p codesigning "$keychain" | awk '/Developer ID Application:/ {print $2; exit}')
  if [[ -z "$identity" ]]; then
    if security find-identity -p codesigning "$keychain" | grep 'Developer ID Application:' >/dev/null; then
      echo '::error::Developer ID identity is invalid. Check expiry and the Apple intermediate certificate.'
    elif security find-certificate -c 'Developer ID Application:' "$keychain" >/dev/null 2>&1; then
      echo '::error::Developer ID certificate has no matching private key. Export the identity from My Certificates.'
    else
      echo '::error::The archive does not contain a Developer ID Application certificate.'
    fi
    exit 1
  fi
  echo "Authorizing codesign for the imported private key"
  security set-key-partition-list -S apple-tool:,apple:,codesign: -k "$password" "$keychain" >/dev/null
  echo "Signing and timestamping Ember.app"
  codesign --force --options runtime --timestamp --sign "$identity" "$app"
else
  echo '::notice::Ad hoc macOS preview. Developer ID is reserved for trusted pushes.'
  codesign --force --sign - "$app"
fi

if [[ "$mode" == developer-id ]]; then
  codesign -dv --verbose=4 "$app" 2>&1 | grep '^Authority=Developer ID Application:' >/dev/null
  echo '::notice::Verified a Developer ID Application signature'
fi

if [[ "${NOTARIZE:-false}" == true ]]; then
  [[ "$mode" == developer-id ]]
  : "${APPLE_ID:?Missing Apple ID}" "${APPLE_TEAM_ID:?Missing team ID}" "${APPLE_APP_PASSWORD:?Missing app-specific password}"
  echo 'Submitting signed application for notarization'
  ditto -c -k --keepParent "$app" "$stage/submit.zip"
  xcrun notarytool submit "$stage/submit.zip" --wait --output-format json \
    --apple-id "$APPLE_ID" --team-id "$APPLE_TEAM_ID" --password "$APPLE_APP_PASSWORD" > "$stage/result.json"
  unset APPLE_ID APPLE_TEAM_ID APPLE_APP_PASSWORD
  status=$(plutil -extract status raw -o - "$stage/result.json")
  if [[ "$status" != Accepted ]]; then
    echo "::error::Apple notarization was not accepted ($status). Review the submission in the developer account."
    exit 1
  fi
  # Ticket distribution can lag slightly behind Apple's acceptance.
  for delay in 0 10 30 60; do
    sleep "$delay"
    if xcrun stapler staple "$app"; then break; fi
  done
  xcrun stapler validate "$app"
fi
codesign --verify --strict "$app"
ditto -c -k --keepParent "$app" "$zip"
unzip -tq "$zip"

# Exercise the extracted deliverable, including its Dock icon and the
# standalone executable's embedded workbench icons.
ditto -x -k "$zip" "$stage/unpacked"
unpacked="$stage/unpacked/Ember.app"
codesign --verify --strict "$unpacked"
icon=$(plutil -extract CFBundleIconFile raw -o - "$unpacked/Contents/Info.plist")
iconutil -c iconset "$unpacked/Contents/Resources/$icon" -o "$stage/check.iconset"
test -s "$stage/check.iconset/icon_512x512@2x.png"
if [[ "${NOTARIZE:-false}" == true ]]; then
  xcrun stapler validate "$unpacked"
  spctl --assess --type execute "$unpacked"
  echo '::notice::Notarization accepted. Verified the stapled ticket and Gatekeeper assessment on the extracted app.'
fi
(cd "$stage" && "$unpacked/Contents/MacOS/ember-ide" --check-icons)
