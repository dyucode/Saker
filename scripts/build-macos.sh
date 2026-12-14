#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-1.5.1}"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/Saker.app"
DMG_PATH="$DIST_DIR/Saker-${VERSION}-macos-arm64.dmg"

echo "=== 1/3 Building Pure-Rust ARM64 NEON Static Kernel (libsaker_core.a) ==="
cd "$ROOT_DIR/rust-core"
cargo build --release --target aarch64-apple-darwin
mkdir -p "$ROOT_DIR/rust-core/lib"
cp "$ROOT_DIR/rust-core/target/aarch64-apple-darwin/release/libsaker_core.a" "$ROOT_DIR/rust-core/lib/libsaker_core.a"
ls -lh "$ROOT_DIR/rust-core/lib/libsaker_core.a"

echo "=== 2/3 Building Native Swift + AppKit Saker v${VERSION} (linked with libsaker_core.a) ==="
cd "$ROOT_DIR"
swift build -c release --arch arm64

BIN_PATH="$(swift build -c release --arch arm64 --show-bin-path)/Saker"
if [ ! -f "$BIN_PATH" ]; then
  echo "ERROR: Missing compiled Swift binary at $BIN_PATH" >&2
  exit 1
fi

# Verify Pure-Rust kernel symbols are statically linked inside the native arm64 Mach-O binary!
# Note: avoid `grep -q` under `set -o pipefail` because closing the pipe early sends SIGPIPE (141) to `nm`.
RUST_SYMS="$(nm "$BIN_PATH" | grep "saker_core_audio_create" || true)"
if [ -z "$RUST_SYMS" ]; then
  echo "ERROR: libsaker_core.a symbols not linked into Saker binary!" >&2
  exit 1
fi
echo "=== Verified Pure-Rust NEON kernel linked statically inside Saker arm64 binary ==="
echo "$RUST_SYMS"

echo "=== 3/3 Assembling Saker.app & Self-Contained Apple Silicon DMG ==="
rm -rf "$APP_DIR" "$DMG_PATH"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Frameworks" "$APP_DIR/Contents/Resources"

cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/Saker"
chmod +x "$APP_DIR/Contents/MacOS/Saker"

# Generate genuine multi-resolution Retina Saker.icns for Finder / Dock / Applications
if [ -f "$ROOT_DIR/assets/brand/saker-icon.png" ] && command -v iconutil >/dev/null 2>&1; then
  ICONSET_DIR="$DIST_DIR/Saker.iconset"
  rm -rf "$ICONSET_DIR"
  mkdir -p "$ICONSET_DIR"
  for sz in 16 32 128 256 512; do
    sips -z "$sz" "$sz" "$ROOT_DIR/assets/brand/saker-icon.png" --out "$ICONSET_DIR/icon_${sz}x${sz}.png" >/dev/null
    sz2=$((sz * 2))
    sips -z "$sz2" "$sz2" "$ROOT_DIR/assets/brand/saker-icon.png" --out "$ICONSET_DIR/icon_${sz}x${sz}@2x.png" >/dev/null
  done
  iconutil -c icns "$ICONSET_DIR" -o "$APP_DIR/Contents/Resources/Saker.icns"
  rm -rf "$ICONSET_DIR"
  echo "=== Generated native Retina Saker.icns ==="
fi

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
    BREW_REFS="$(otool -L "$APP_DIR/Contents/Frameworks/libmpv.2.dylib" | grep "/opt/homebrew" || true)"
    if [ -n "$BREW_REFS" ]; then
      echo "ERROR: Unbundled /opt/homebrew reference remained in libmpv.2.dylib!" >&2
      echo "$BREW_REFS" >&2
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
  <string>Saker</string>
  <key>CFBundleIdentifier</key>
  <string>com.dyucode.saker</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleExecutable</key>
  <string>Saker</string>
  <key>CFBundleIconFile</key>
  <string>Saker</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key>
  <true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Media File</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>mp4</string>
        <string>mkv</string>
        <string>mov</string>
        <string>m4v</string>
        <string>webm</string>
        <string>avi</string>
        <string>ts</string>
        <string>m2ts</string>
        <string>flac</string>
        <string>alac</string>
        <string>wav</string>
        <string>mp3</string>
        <string>m4a</string>
        <string>aac</string>
        <string>opus</string>
        <string>dsf</string>
        <string>dff</string>
        <string>cue</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
EOF

# Ad-hoc sign so Apple Silicon Gatekeeper allows local launch cleanly
codesign --force --deep --sign - "$APP_DIR" || true

# Pack compressed Apple Silicon DMG
hdiutil create -volname "Saker ${VERSION}" -srcfolder "$APP_DIR" -ov -format UDZO "$DMG_PATH"
shasum -a 256 "$DMG_PATH"
echo "=== SUCCESS: $DMG_PATH ==="
