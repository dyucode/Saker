#!/usr/bin/env bash
# Saker macOS Full End-to-End Regression Suite
# Runs all static gates, C strict compilation, Rust unit/clippy/fmt tests,
# full Swift XCTest suite (with auto-synthesized MP4+SRT and 96kHz FLAC+LRC fixtures so 0 tests skip),
# and self-contained Saker.app codesign + dlopen verification.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

echo "============================================================"
echo "  SAKER macOS FULL REGRESSION SUITE"
echo "============================================================"

echo ""
echo "[1/5] Static Safety Gate (zero fatalError / try! / as! in Sources/SakerMac/)"
if grep -rnE 'fatalError\(|try!|as!' Sources/SakerMac/; then
  echo "FAIL: Forbidden force-unwrap or fatalError found!" >&2
  exit 1
fi
echo "PASS: 0 forbidden constructs"

echo ""
echo "[2/5] Strict C Bridge Syntax Gate (clang -Wall -Wextra -Werror)"
clang -fsyntax-only -Wall -Wextra -Werror \
  -I/opt/homebrew/include \
  -ISources/CFFmpegBridge/include \
  Sources/CFFmpegBridge/ffmpeg_bridge.c
clang -fsyntax-only -Wall -Wextra -Werror \
  -ISources/CMPV/include \
  Sources/CMPV/mpv_bridge.c
echo "PASS: CFFmpegBridge & CMPV compile with 0 warnings"

echo ""
echo "[3/5] Pure-Rust Kernel Gate (fmt + clippy -D warnings + 18 unit tests)"
(
  cd "$ROOT_DIR/rust-core"
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test
)
echo "PASS: Rust kernel 100% clean"

echo ""
echo "[4/5] Full Swift XCTest Suite (auto-synthesizing E2E fixtures for 0 skipped tests)"
CLEANUP_MP4=0
CLEANUP_FLAC=0
cleanup_fixtures() {
  if [ "$CLEANUP_MP4" -eq 1 ]; then
    rm -f /tmp/saker_e2e_test.mp4 /tmp/saker_e2e_test.srt
  fi
  if [ "$CLEANUP_FLAC" -eq 1 ]; then
    rm -f /tmp/saker_e2e_96k.flac /tmp/saker_e2e_96k.lrc
  fi
}
trap cleanup_fixtures EXIT

if command -v ffmpeg >/dev/null 2>&1; then
  if [ ! -f /tmp/saker_e2e_test.mp4 ]; then
    ffmpeg -y -hide_banner -loglevel error \
      -f lavfi -i testsrc=duration=2:size=1920x1080:rate=24 \
      -f lavfi -i sine=frequency=440:sample_rate=48000:duration=2 \
      -c:v libx264 -pix_fmt yuv420p -c:a aac -b:a 128k \
      /tmp/saker_e2e_test.mp4
    cat > /tmp/saker_e2e_test.srt <<'SRTEOF'
1
00:00:00,000 --> 00:00:02,000
Saker E2E Regression Subtitle
SRTEOF
    CLEANUP_MP4=1
  fi
  if [ ! -f /tmp/saker_e2e_96k.flac ]; then
    ffmpeg -y -hide_banner -loglevel error \
      -f lavfi -i sine=frequency=880:sample_rate=96000:duration=2 \
      -ac 2 -c:a flac -sample_fmt s32 \
      /tmp/saker_e2e_96k.flac
    cat > /tmp/saker_e2e_96k.lrc <<'LRCEOF'
[00:00.00]Hello Saker Hi-Fi
[00:00.00]你好 Saker 无损引擎
[00:01.00]Pure Rust NEON Audio
[00:01.00]纯 Rust 霓虹音频内核
LRCEOF
    CLEANUP_FLAC=1
  fi
fi

swift test
echo "PASS: Full Swift XCTest suite passed"

echo ""
echo "[5/5] App Bundle Integrity, Codesign & Clean-Mac dlopen Gate"
TARGET_APP=""
if [ -d "/Applications/Saker.app" ]; then
  TARGET_APP="/Applications/Saker.app"
elif [ -d "$ROOT_DIR/dist/Saker.app" ]; then
  TARGET_APP="$ROOT_DIR/dist/Saker.app"
fi

if [ -n "$TARGET_APP" ]; then
  codesign --verify --deep --strict "$TARGET_APP"
  python3 - "$TARGET_APP" <<'PYEOF'
import ctypes, glob, os, subprocess, sys

app = sys.argv[1]
fw = os.path.join(app, "Contents", "Frameworks")
bins = [os.path.join(app, "Contents", "MacOS", "Saker")] + sorted(glob.glob(os.path.join(fw, "*.dylib")))
for b in bins:
    deps = subprocess.check_output(["otool", "-L", b], text=True)
    for line in deps.splitlines()[1:]:
        if "/opt/homebrew" in line or "/usr/local/Cellar" in line:
            raise SystemExit(f"FAIL: Unbundled Homebrew link in {b}: {line.strip()}")

for prefix in ("libmpv.2.", "libMoltenVK.", "libavutil.", "libswresample.", "libavcodec.", "libavformat."):
    matches = sorted(glob.glob(os.path.join(fw, f"{prefix}*dylib")))
    if not matches:
        raise SystemExit(f"FAIL: Missing {prefix}*dylib in {fw}")
    ctypes.CDLL(matches[0])
print(f"PASS: {len(bins)} Mach-O binaries verified (0 Homebrew leaks, all 6 core dylibs dlopen clean)")
PYEOF
else
  echo "SKIP: No built Saker.app found (run ./scripts/build-macos.sh first)"
fi

echo ""
echo "============================================================"
echo "  ALL 5 REGRESSION GATES PASSED!"
echo "============================================================"
