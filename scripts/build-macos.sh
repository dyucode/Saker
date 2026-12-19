#!/usr/bin/env bash
set -euo pipefail

VERSION="${1:-1.5.1}"
ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
DIST_DIR="$ROOT_DIR/dist"
APP_DIR="$DIST_DIR/Saker.app"
DMG_STAGING="$DIST_DIR/dmg_staging"
DMG_PATH="$DIST_DIR/Saker-${VERSION}-macos-arm64.dmg"

echo "=== 1/4 Building Pure-Rust ARM64 NEON Static Kernel (libsaker_core.a) ==="
cd "$ROOT_DIR/rust-core"
cargo build --release --target aarch64-apple-darwin
mkdir -p "$ROOT_DIR/rust-core/lib"
cp "$ROOT_DIR/rust-core/target/aarch64-apple-darwin/release/libsaker_core.a" "$ROOT_DIR/rust-core/lib/libsaker_core.a"
ls -lh "$ROOT_DIR/rust-core/lib/libsaker_core.a"

echo "=== 2/4 Building Native Swift + AppKit Saker v${VERSION} (linked with libsaker_core.a) ==="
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

echo "=== 3/4 Assembling Self-Contained Saker.app (libmpv + MoltenVK + Retina Icons) ==="
rm -rf "$APP_DIR" "$DMG_STAGING" "$DMG_PATH"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Frameworks" "$APP_DIR/Contents/Resources"

cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/Saker"
chmod +x "$APP_DIR/Contents/MacOS/Saker"

build_icns() {
  local src_png="$1"
  local out_icns="$2"
  if [ -f "$src_png" ] && command -v iconutil >/dev/null 2>&1; then
    local iconset_dir="$DIST_DIR/tmp_icon.iconset"
    rm -rf "$iconset_dir"
    mkdir -p "$iconset_dir"
    for sz in 16 32 128 256 512; do
      sips -z "$sz" "$sz" "$src_png" --out "$iconset_dir/icon_${sz}x${sz}.png" >/dev/null
      local sz2=$((sz * 2))
      sips -z "$sz2" "$sz2" "$src_png" --out "$iconset_dir/icon_${sz}x${sz}@2x.png" >/dev/null
    done
    iconutil -c icns "$iconset_dir" -o "$out_icns"
    rm -rf "$iconset_dir"
  fi
}

build_icns "$ROOT_DIR/assets/brand/saker-icon.png" "$APP_DIR/Contents/Resources/Saker.icns"
build_icns "$ROOT_DIR/assets/brand/saker-file.png" "$APP_DIR/Contents/Resources/SakerFile.icns"

# Hard prerequisite gate: never silently produce a broken DMG missing libmpv or dylibbundler!
MPV_SRC="/opt/homebrew/lib/libmpv.2.dylib"
if [ ! -f "$MPV_SRC" ] && command -v brew >/dev/null 2>&1; then
  BREW_MPV="$(brew --prefix mpv 2>/dev/null || true)/lib/libmpv.2.dylib"
  if [ -f "$BREW_MPV" ]; then MPV_SRC="$BREW_MPV"; fi
fi
if [ ! -f "$MPV_SRC" ]; then
  echo "ERROR: libmpv.2.dylib not found (run: brew install mpv dylibbundler molten-vk)" >&2
  exit 1
fi
if ! command -v dylibbundler >/dev/null 2>&1; then
  echo "ERROR: dylibbundler not found (run: brew install dylibbundler)" >&2
  exit 1
fi

cp -L "$MPV_SRC" "$APP_DIR/Contents/Frameworks/libmpv.2.dylib"
chmod u+w "$APP_DIR/Contents/Frameworks/libmpv.2.dylib"
install_name_tool -id "@loader_path/libmpv.2.dylib" "$APP_DIR/Contents/Frameworks/libmpv.2.dylib"

echo "=== Bundling transitive dylibs with dylibbundler (@loader_path) ==="
dylibbundler -of -b \
  -x "$APP_DIR/Contents/Frameworks/libmpv.2.dylib" \
  -d "$APP_DIR/Contents/Frameworks" \
  -p "@loader_path"

# Bundle MoltenVK (Vulkan -> Metal XDR EDR driver) + relocatable Vulkan ICD manifest
MVK_SRC="/opt/homebrew/lib/libMoltenVK.dylib"
if [ ! -f "$MVK_SRC" ] && command -v brew >/dev/null 2>&1; then
  BREW_MVK="$(brew --prefix molten-vk 2>/dev/null || true)/lib/libMoltenVK.dylib"
  if [ -f "$BREW_MVK" ]; then MVK_SRC="$BREW_MVK"; fi
fi
if [ -f "$MVK_SRC" ]; then
  echo "=== Bundling MoltenVK for Metal EDR (gpu-next / macvk) ==="
  cp -L "$MVK_SRC" "$APP_DIR/Contents/Frameworks/libMoltenVK.dylib"
  chmod u+w "$APP_DIR/Contents/Frameworks/libMoltenVK.dylib"
  install_name_tool -id "@loader_path/libMoltenVK.dylib" "$APP_DIR/Contents/Frameworks/libMoltenVK.dylib"
  dylibbundler -of -b \
    -x "$APP_DIR/Contents/Frameworks/libMoltenVK.dylib" \
    -d "$APP_DIR/Contents/Frameworks" \
    -p "@loader_path"
  mkdir -p "$APP_DIR/Contents/Resources/vulkan/icd.d"
  cat > "$APP_DIR/Contents/Resources/vulkan/icd.d/MoltenVK_icd.json" <<'ICDEOF'
{
    "file_format_version": "1.0.0",
    "ICD": {
        "library_path": "../../../Frameworks/libMoltenVK.dylib",
        "api_version": "1.2.0",
        "is_portability_driver": true
    }
}
ICDEOF
else
  echo "WARNING: libMoltenVK.dylib not found on build host; Metal gpu-next will fall back to OpenGL Core." >&2
fi

# CRITICAL FIX: `dylibbundler` can rewrite multiple upstream Swift/Homebrew rpaths into duplicate
# `LC_RPATH '@loader_path/'` entries, which macOS dyld hard-rejects at `dlopen()` on clean Macs!
# Deduplicate all LC_RPATH load commands and verify zero `/opt/homebrew` references across ALL dylibs.
python3 - "$APP_DIR" <<'PYEOF'
import glob, os, re, subprocess, sys

app_dir = sys.argv[1]
fw_dir = os.path.join(app_dir, "Contents", "Frameworks")
binaries = [os.path.join(app_dir, "Contents", "MacOS", "Saker")] + sorted(glob.glob(os.path.join(fw_dir, "*.dylib")))

for b in binaries:
    os.chmod(b, 0o755)
    out = subprocess.check_output(["otool", "-l", b], text=True)
    lines = out.splitlines()
    rpaths = []
    for idx, line in enumerate(lines):
        if "cmd LC_RPATH" in line:
            for j in range(idx + 1, min(idx + 5, len(lines))):
                m = re.search(r"path\s+(.+?)\s+\(offset", lines[j])
                if m:
                    rpaths.append(m.group(1))
                    break

    # Remove duplicate or build-host-specific LC_RPATH commands.
    # Note: `install_name_tool -delete_rpath <X>` deletes the first matching LC_RPATH,
    # so deleting duplicates N-1 times leaves exactly 1 clean entry!
    counts = {}
    for rp in rpaths:
        counts[rp] = counts.get(rp, 0) + 1

    for rp, cnt in counts.items():
        if rp.startswith("/opt/homebrew") or rp.startswith("/usr/local/Cellar"):
            for _ in range(cnt):
                subprocess.check_call(["install_name_tool", "-delete_rpath", rp, b])
        elif cnt > 1:
            for _ in range(cnt - 1):
                subprocess.check_call(["install_name_tool", "-delete_rpath", rp, b])

    # Verify zero remaining duplicate LC_RPATHs and zero /opt/homebrew dylib links
    out_after = subprocess.check_output(["otool", "-l", b], text=True)
    after_rpaths = []
    after_lines = out_after.splitlines()
    for idx, line in enumerate(after_lines):
        if "cmd LC_RPATH" in line:
            for j in range(idx + 1, min(idx + 5, len(after_lines))):
                m = re.search(r"path\s+(.+?)\s+\(offset", after_lines[j])
                if m:
                    after_rpaths.append(m.group(1))
                    break
    if len(after_rpaths) != len(set(after_rpaths)):
        raise SystemExit(f"ERROR: Duplicate LC_RPATH remained in {b}: {after_rpaths}")

    deps = subprocess.check_output(["otool", "-L", b], text=True)
    for dep_line in deps.splitlines()[1:]:
        if "/opt/homebrew" in dep_line or "/usr/local/Cellar" in dep_line:
            raise SystemExit(f"ERROR: Unbundled Homebrew reference in {b}: {dep_line.strip()}")

print(f"=== Verified {len(binaries)} Mach-O binaries: 0 duplicate LC_RPATHs, 0 /opt/homebrew links ===")
PYEOF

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
  <key>LSApplicationCategoryType</key>
  <string>public.app-category.video</string>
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
      <string>Cinema Video File</string>
      <key>CFBundleTypeIconFile</key>
      <string>SakerFile</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>Default</string>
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
        <string>mts</string>
        <string>flv</string>
        <string>wmv</string>
        <string>mpg</string>
        <string>mpeg</string>
        <string>iso</string>
      </array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Hi-Fi Lossless Audio &amp; DSD</string>
      <key>CFBundleTypeIconFile</key>
      <string>SakerFile</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>Default</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>flac</string>
        <string>alac</string>
        <string>wav</string>
        <string>aiff</string>
        <string>aif</string>
        <string>mp3</string>
        <string>m4a</string>
        <string>aac</string>
        <string>ogg</string>
        <string>opus</string>
        <string>ape</string>
        <string>wv</string>
        <string>dsf</string>
        <string>dff</string>
        <string>cue</string>
      </array>
    </dict>
    <dict>
      <key>CFBundleTypeName</key>
      <string>Media Folder</string>
      <key>CFBundleTypeRole</key>
      <string>Viewer</string>
      <key>LSHandlerRank</key>
      <string>Alternate</string>
      <key>LSItemContentTypes</key>
      <array>
        <string>public.folder</string>
      </array>
    </dict>
  </array>
</dict>
</plist>
EOF

echo "=== 4/4 Stripping Debug Symbols, Signing Frameworks, Verifying dlopen & Packing DMG ==="
strip -x "$APP_DIR/Contents/MacOS/Saker" 2>/dev/null || true
for dylib in "$APP_DIR"/Contents/Frameworks/*.dylib; do
  strip -x "$dylib" 2>/dev/null || true
done
CODESIGN_ID="${SAKER_CODESIGN_IDENTITY:--}"
for dylib in "$APP_DIR"/Contents/Frameworks/*.dylib; do
  codesign --force --sign "$CODESIGN_ID" "$dylib"
done
codesign --force --sign "$CODESIGN_ID" "$APP_DIR"
codesign --verify --deep --strict "$APP_DIR"

# Live Clean-Mac `dlopen` verification gate: guarantees bundled `libmpv.2.dylib`, `libMoltenVK.dylib`,
# and FFmpeg (`libavformat`/`libavcodec`/`libavutil`/`libswresample` for NativeMKVSampleBufferEngine)
# all load cleanly into a fresh process without dyld `LC_RPATH` or signature failures!
python3 - "$APP_DIR" <<'PYEOF'
import ctypes, glob, os, sys
fw = os.path.join(sys.argv[1], "Contents", "Frameworks")
mpv_path = os.path.join(fw, "libmpv.2.dylib")
ctypes.CDLL(mpv_path)
print("dlopen verified:", mpv_path)
mvk_path = os.path.join(fw, "libMoltenVK.dylib")
if os.path.exists(mvk_path):
    ctypes.CDLL(mvk_path)
    print("dlopen verified:", mvk_path)
for prefix in ("libavutil.", "libswresample.", "libavcodec.", "libavformat."):
    matches = sorted(glob.glob(os.path.join(fw, f"{prefix}*.dylib")))
    if not matches:
        raise SystemExit(f"ERROR: Missing bundled {prefix}*.dylib for NativeMKVSampleBufferEngine")
    ctypes.CDLL(matches[0])
    print("dlopen verified:", matches[0])
PYEOF

# Assemble user-friendly DMG root with `/Applications` drag-install shortcut
mkdir -p "$DMG_STAGING"
cp -R "$APP_DIR" "$DMG_STAGING/Saker.app"
ln -s /Applications "$DMG_STAGING/Applications"

hdiutil create -volname "Saker ${VERSION}" -srcfolder "$DMG_STAGING" -ov -format UDZO "$DMG_PATH"
rm -rf "$DMG_STAGING"
shasum -a 256 "$DMG_PATH"
echo "=== SUCCESS: $DMG_PATH ==="
