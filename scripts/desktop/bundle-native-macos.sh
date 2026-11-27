#!/usr/bin/env bash
# Package an already-built native executable; do not build or launch the app.
# Both profiles use desktop data unless isolated development data is requested.
set -euo pipefail
cd "$(dirname "$0")/../.."
if [ "$(uname -s)" != Darwin ]; then
  echo 'macOS app bundles must be packaged on macOS.' >&2
  exit 1
fi

native_profile="${1:-release}"
native_target="${2:-${CARGO_TARGET_DIR:-target}}/$native_profile"
native_version="${3:-$(sed -n 's/^version = "\([^"]*\)".*/\1/p' Cargo.toml)}"
native_data_mode="${4:-foundry-data}"
case "$native_data_mode" in
  dev-data|foundry-data) ;;
  *) echo "Unknown data mode: $native_data_mode" >&2; exit 1 ;;
esac
native_bundle="$native_target/Foundry.app"
native_binary="$native_target/foundry-gpui"
native_helper_binary="$native_target/foundry-helper"
for binary in "$native_binary" "$native_helper_binary"; do
  if [ ! -f "$binary" ]; then
    echo "Missing native executable: $binary" >&2
    echo 'Build it with cargo first, or use npm run build.' >&2
    exit 1
  fi
done
python3 scripts/desktop/verify-macos-target.py "$native_binary" "$native_helper_binary"

mkdir -p "$native_bundle/Contents/MacOS" "$native_bundle/Contents/Resources"
# Replace the inode atomically so macOS does not reuse an older signature cache.
cp "$native_binary" "$native_bundle/Contents/MacOS/foundry-gpui.next"
mv -f "$native_bundle/Contents/MacOS/foundry-gpui.next" "$native_bundle/Contents/MacOS/foundry-gpui"
cp crates/foundry-gpui/assets/icon.icns "$native_bundle/Contents/Resources/foundry.icns"
# Ship the app's attribution and the license texts for GPUI and embedded assets.
# Add these before signing so the signature covers the notices too.
native_licenses="$native_bundle/Contents/Resources/licenses"
mkdir -p "$native_licenses"
cp LICENSE NOTICE licenses/LICENSE-GPUI-APACHE licenses/LICENSE-UPSTREAM-MIT licenses/LICENSE-BASE-MIT \
  licenses/LICENSE-MACCY-MIT licenses/LICENSE-OBEL-MONO-OFL "$native_licenses/"
cp crates/foundry-gpui/assets/hugeicons.LICENSE \
  crates/foundry-gpui/assets/dark-plus.LICENSE \
  crates/foundry-editor/assets/native-editor.LICENSE.txt "$native_licenses/"
cp crates/foundry-gpui/assets/material/LICENSE "$native_licenses/material-icons.LICENSE"
# libghostty-vt and its Unicode implementation are linked into the executable.
cp vendor/libghostty-vt/LICENSE "$native_licenses/ghostty-vt.LICENSE"
cp vendor/libghostty-vt/UUCODE-LICENSE vendor/libghostty-vt/UNICODE-LICENSE \
  vendor/libghostty-vt/BJOERN-HOEHRMANN-LICENSE "$native_licenses/"
# Launch the binary itself: an exec'ing launcher changes the pid version, and macOS
# then refuses the menu bar item. The app reads FoundryDataMode from Info.plist.
native_executable="foundry-gpui"
rm -f "$native_bundle/Contents/MacOS/foundry-launcher"
# Repackaging can reuse a development bundle made before Meetings was built in.
for former_plugin in github gitlab jira meetings; do
  rm -f "$native_bundle/Contents/PlugIns/foundry-$former_plugin-plugin"
done
cat > "$native_bundle/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>$native_executable</string>
<key>FoundryDataMode</key><string>$native_data_mode</string>
<key>CFBundleIdentifier</key><string>com.nelsontran.foundry</string>
<key>CFBundleName</key><string>Foundry</string>
<key>CFBundleDisplayName</key><string>Foundry</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$native_version</string>
<key>CFBundleVersion</key><string>$native_version</string>
<key>CFBundleIconFile</key><string>foundry.icns</string>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
# A nested app with its own identity: sharing the main bundle's would make macOS
# treat Foundry as running after Quit, so the Dock could no longer launch it.
# Remove only the generated legacy bundle when repackaging an older build.
rm -rf "$native_bundle/Contents/Helpers/Foundry Clipboard.app"
native_helper="$native_bundle/Contents/Helpers/Foundry Helper.app"
mkdir -p "$native_helper/Contents/MacOS"
cp "$native_helper_binary" "$native_helper/Contents/MacOS/foundry-helper.next"
mv -f "$native_helper/Contents/MacOS/foundry-helper.next" "$native_helper/Contents/MacOS/foundry-helper"
cat > "$native_helper/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>foundry-helper</string>
<key>CFBundleIdentifier</key><string>com.nelsontran.foundry.helper</string>
<key>CFBundleName</key><string>Foundry Helper</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$native_version</string>
<key>CFBundleVersion</key><string>$native_version</string>
<key>LSMinimumSystemVersion</key><string>26.0</string>
<key>NSMicrophoneUsageDescription</key><string>Dictation and Meetings use your selected microphone only while active. Speech stays on this Mac.</string>
<key>NSAudioCaptureUsageDescription</key><string>Meetings transcribes system audio only while you record. No audio is saved.</string>
<key>NSPrincipalClass</key><string>NSApplication</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST
# Release configuration is explicit; never attach development data to a feed.
python3 scripts/desktop/native-bundle-plist.py "$native_bundle/Contents/Info.plist"
if [ -n "${FOUNDRY_SPARKLE_FRAMEWORK:-}" ]; then
  mkdir -p "$native_bundle/Contents/Frameworks"
  # Framework resources can change between files and directories across SDKs.
  # Replace the generated copy instead of overlaying incompatible layouts.
  rm -rf "$native_bundle/Contents/Frameworks/Sparkle.framework"
  ditto "$FOUNDRY_SPARKLE_FRAMEWORK" "$native_bundle/Contents/Frameworks/Sparkle.framework"
  cp "$(dirname "$FOUNDRY_SPARKLE_FRAMEWORK")/LICENSE" "$native_licenses/Sparkle-LICENSE"
else
  rm -rf "$native_bundle/Contents/Frameworks/Sparkle.framework"
fi
native_identity="${FOUNDRY_SIGNING_IDENTITY:--}"
if [ "$native_identity" = - ]; then
  codesign --force --sign - --entitlements scripts/desktop/native-entitlements.plist "$native_helper"
  codesign --force --sign - "$native_bundle"
else
  # Sparkle contains nested executables; sign from the leaves toward the root.
  python3 scripts/desktop/sign-native-bundle.py "$native_bundle" "$native_identity"
fi
codesign --verify --deep --strict "$native_bundle"
printf 'App: %s\n' "$native_bundle"
