#!/usr/bin/env bash
# Build a portable Linux tarball with a desktop entry and install script.
set -euo pipefail
cd "$(dirname "$0")/.."

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
ARCH="$(uname -m)"
NAME="jellyamp-$VERSION-linux-$ARCH"
STAGE="dist/$NAME"

cargo build --release --locked

rm -rf "$STAGE" "dist/$NAME.tar.gz"
mkdir -p "$STAGE/bin" \
    "$STAGE/share/applications" \
    "$STAGE/share/icons/hicolor/256x256/apps"

install -m755 "target/release/jellyamp" "$STAGE/bin/jellyamp"
install -m644 "packaging/linux/jellyamp.desktop" "$STAGE/share/applications/jellyamp.desktop"
install -m644 "assets/icon-256.png" "$STAGE/share/icons/hicolor/256x256/apps/jellyamp.png"
install -m755 "packaging/linux/install.sh" "$STAGE/install.sh"
cp README.md LICENSE "$STAGE/"

tar -C dist -czf "dist/$NAME.tar.gz" "$NAME"
echo "Built dist/$NAME.tar.gz"
