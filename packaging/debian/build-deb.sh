#!/usr/bin/env bash
# Build a Debian package for Saker (Linux ARM64 / NVIDIA Jetson).
# Usage: packaging/debian/build-deb.sh [version]
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
CRATE="$ROOT/saker-linux"
VERSION="${1:-$(grep -m1 '^version' "$CRATE/Cargo.toml" | cut -d'"' -f2)}"
ARCH="$(dpkg --print-architecture)"
OUT="$ROOT/dist"
PKG="$(mktemp -d)"
chmod 755 "$PKG"
trap 'rm -rf "$PKG"' EXIT

cargo build --release --manifest-path "$CRATE/Cargo.toml"

install -Dm755 "$CRATE/target/release/saker" "$PKG/usr/bin/saker"
install -Dm644 "$ROOT/packaging/debian/saker.desktop" "$PKG/usr/share/applications/saker.desktop"
install -Dm644 "$ROOT/packaging/debian/saker-256.png" "$PKG/usr/share/icons/hicolor/256x256/apps/saker.png"
install -Dm644 "$ROOT/packaging/debian/saker-512.png" "$PKG/usr/share/icons/hicolor/512x512/apps/saker.png"

mkdir -p "$PKG/DEBIAN"
cat > "$PKG/DEBIAN/control" <<EOF
Package: saker
Version: ${VERSION}
Architecture: ${ARCH}
Maintainer: Daniel <dyucode@users.noreply.github.com>
Depends: libgtk-4-1, libadwaita-1-0, libmpv2, libgstreamer1.0-0, libgstreamer-plugins-base1.0-0, gstreamer1.0-plugins-good, gstreamer1.0-plugins-bad
Section: video
Priority: optional
Homepage: https://github.com/dyucode/Saker/tree/linux
Description: Native Rust media player for Linux and NVIDIA Jetson
 GTK4 / libadwaita interface with NVDEC hardware decoding on Jetson
 (nvv4l2decoder) and a libmpv fallback engine for every other format.
EOF

cat > "$PKG/DEBIAN/postinst" <<'EOF'
#!/bin/sh
set -e
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor || true
command -v update-desktop-database >/dev/null && update-desktop-database -q /usr/share/applications || true
EOF
chmod 755 "$PKG/DEBIAN/postinst"

mkdir -p "$OUT"
dpkg-deb --root-owner-group --build "$PKG" "$OUT/saker_${VERSION}_${ARCH}.deb"
echo "Built $OUT/saker_${VERSION}_${ARCH}.deb"
