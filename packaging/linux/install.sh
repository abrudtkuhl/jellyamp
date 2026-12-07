#!/usr/bin/env bash
# Install JellyAmp for the current user (or a custom prefix).
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
while [[ $# -gt 0 ]]; do
    case "$1" in
        --prefix) PREFIX="$2"; shift 2 ;;
        -h|--help)
            echo "Usage: $0 [--prefix DIR]   (default: \$HOME/.local)"
            exit 0
            ;;
        *) echo "Unknown option: $1" >&2; exit 2 ;;
    esac
done

HERE="$(cd "$(dirname "$0")" && pwd)"

install -Dm755 "$HERE/bin/jellyamp" "$PREFIX/bin/jellyamp"
install -Dm644 "$HERE/share/icons/hicolor/256x256/apps/jellyamp.png" \
    "$PREFIX/share/icons/hicolor/256x256/apps/jellyamp.png"
sed "s|^Exec=.*|Exec=$PREFIX/bin/jellyamp|" "$HERE/share/applications/jellyamp.desktop" \
    | install -Dm644 /dev/stdin "$PREFIX/share/applications/jellyamp.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$PREFIX/share/applications" >/dev/null 2>&1 || true
fi

echo "Installed JellyAmp to $PREFIX"
echo "Run: $PREFIX/bin/jellyamp"
