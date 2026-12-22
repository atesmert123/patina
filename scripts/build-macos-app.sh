#!/usr/bin/env bash
set -euo pipefail

# Run this script on macOS. Native WKWebView apps cannot be linked into a
# working .app bundle from Linux or Windows.
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "This build must run on macOS (WKWebView / Apple frameworks are required)." >&2
  exit 2
fi

ARCH="${PATINA_ARCH:-$(uname -m)}"
case "$ARCH" in
  arm64|aarch64) TARGET="aarch64-apple-darwin" ;;
  x86_64) TARGET="x86_64-apple-darwin" ;;
  *) echo "Unsupported Mac architecture: $ARCH" >&2; exit 2 ;;
esac

command -v cargo >/dev/null || { echo "Install Rust via rustup first." >&2; exit 2; }
command -v plutil >/dev/null || { echo "plutil is required." >&2; exit 2; }

cargo build --release --target "$TARGET"
BIN="${CARGO_TARGET_DIR:-target}/$TARGET/release/patina"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[[ -x "$BIN" ]] || { echo "Build did not produce $BIN" >&2; exit 1; }

APP="${PATINA_APP_OUTPUT:-$ROOT/dist/Patina.app}"
CONTENTS="$APP/Contents"
MACOS="$CONTENTS/MacOS"
RES="$CONTENTS/Resources"
rm -rf "$APP"
mkdir -p "$MACOS" "$RES"
cp "$BIN" "$MACOS/Patina"
chmod 755 "$MACOS/Patina"

# Use the last chosen icon when settings are available on this Mac; otherwise
# use the default Patina icon. The running app also reapplies this saved choice
# to the window and Dock every launch.
ICON_STYLE="patina_bare"
SETTINGS="$HOME/Library/Application Support/patina/settings.json"
if [[ -f "$SETTINGS" ]]; then
  DETECTED="$(python3 - "$SETTINGS" <<'PY'
import json,sys
try:
    data=json.load(open(sys.argv[1]))
    print(data.get('home',{}).get('app_icon','patina_bare'))
except Exception:
    print('patina_bare')
PY
)"
  if [[ -f "assets/patina_styles/${DETECTED}.icns" ]]; then ICON_STYLE="$DETECTED"; fi
fi
cp "assets/patina_styles/${ICON_STYLE}.icns" "$RES/Patina.icns"

cat > "$CONTENTS/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>Patina</string>
  <key>CFBundleIdentifier</key><string>com.patina.browser</string>
  <key>CFBundleName</key><string>Patina</string>
  <key>CFBundleDisplayName</key><string>Patina</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleIconFile</key><string>Patina</string>
  <key>CFBundleShortVersionString</key><string>${VERSION}</string>
  <key>CFBundleVersion</key><string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key><string>12.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
  <!-- Downloads made by Patina are checked by Gatekeeper. -->
  <key>LSFileQuarantineEnabled</key><true/>
  <!-- Without these texts macOS closes the app when a website asks for access. -->
  <key>NSCameraUsageDescription</key><string>A website you are visiting wants to use the camera.</string>
  <key>NSMicrophoneUsageDescription</key><string>A website you are visiting wants to use the microphone.</string>
  <key>NSLocationWhenInUseUsageDescription</key><string>A website you are visiting wants to know your location.</string>
  <key>NSLocationUsageDescription</key><string>A website you are visiting wants to know your location.</string>
  <!-- A browser has to be able to open plain http websites. -->
  <key>NSAppTransportSecurity</key><dict>
    <key>NSAllowsArbitraryLoadsInWebContent</key><true/>
    <key>NSAllowsLocalNetworking</key><true/>
  </dict>
  <!-- Lets Patina be chosen as the default browser in System Settings. -->
  <key>CFBundleURLTypes</key><array><dict>
    <key>CFBundleURLName</key><string>Web site URL</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>CFBundleURLSchemes</key><array><string>http</string><string>https</string></array>
  </dict></array>
  <key>CFBundleDocumentTypes</key><array><dict>
    <key>CFBundleTypeName</key><string>Web page</string>
    <key>CFBundleTypeRole</key><string>Viewer</string>
    <key>LSHandlerRank</key><string>Alternate</string>
    <key>LSItemContentTypes</key><array><string>public.html</string><string>public.xhtml</string></array>
  </dict></array>
</dict></plist>
PLIST
plutil -lint "$CONTENTS/Info.plist"

# Ad-hoc signing allows local testing; distribution needs Developer ID signing
# and notarization with the owner's Apple Developer credentials.
codesign --force --deep --sign - "$APP"
echo "Created: $APP"
echo "Icon included: ${ICON_STYLE}"
