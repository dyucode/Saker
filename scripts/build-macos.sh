#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-1.4.0}"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/Saker.app"
DMG_PATH="$DIST_DIR/Saker-${VERSION}-macos-arm64.dmg"

echo "=== Building Saker v${VERSION} for macOS Apple Silicon (aarch64-apple-darwin) ==="
cd "$ROOT_DIR"
cargo build --release --target aarch64-apple-darwin

BIN_PATH="$ROOT_DIR/target/aarch64-apple-darwin/release/saker"
if [ ! -f "$BIN_PATH" ]; then
  echo "ERROR: Missing compiled binary at $BIN_PATH" >&2
  exit 1
fi

rm -rf "$APP_DIR" "$DMG_PATH"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Frameworks" "$APP_DIR/Contents/Resources"

cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/saker"
chmod +x "$APP_DIR/Contents/MacOS/saker"

# Bundle libmpv.2.dylib + all transitive Homebrew dylibs (zero Homebrew dependency on clean Macs!)
if [ -f "/opt/homebrew/lib/libmpv.2.dylib" ]; then
  cp -L "/opt/homebrew/lib/libmpv.2.dylib" "$APP_DIR/Contents/Frameworks/libmpv.2.dylib"
  chmod u+w "$APP_DIR/Contents/Frameworks/libmpv.2.dylib"
  install_name_tool -id "@loader_path/libmpv.2.dylib" "$APP_DIR/Contents/Frameworks/libmpv.2.dylib"
  if command -v dylibbundler >/dev/null 2>&1; then
    echo "=== Bundling transitive dylibs with dylibbundler (@loader_path) ==="
    dylibbundler -of -b \
      -x "$APP_DIR/Contents/Frameworks/libmpv.2.dylib" \
      -d "$APP_DIR/Contents/Frameworks" \
      -p "@loader_path"
    if otool -L "$APP_DIR/Contents/Frameworks/libmpv.2.dylib" | grep -q "/opt/homebrew"; then
      echo "ERROR: Unbundled /opt/homebrew reference remained in libmpv.2.dylib!" >&2
      otool -L "$APP_DIR/Contents/Frameworks/libmpv.2.dylib" >&2
      exit 1
    fi
    echo "=== Self-contained Frameworks/ verified (0 /opt/homebrew refs) ==="
  fi
fi

cat > "$APP_DIR/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key>
  <string>Saker</string>
  <key>CFBundleDisplayName</key>
  <string>Saker Player</string>
  <key>CFBundleIdentifier</key>
  <string>com.dyucode.saker</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>saker</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
</dict>
</plist>
EOF

# Ad-hoc sign so Apple Silicon Gatekeeper allows local launch cleanly
codesign --force --deep --sign - "$APP_DIR" || true

# Pack compressed Apple Silicon DMG
hdiutil create -volname "Saker ${VERSION}" -srcfolder "$APP_DIR" -ov -format UDZO "$DMG_PATH"
shasum -a 256 "$DMG_PATH"
echo "=== SUCCESS: $DMG_PATH ==="
