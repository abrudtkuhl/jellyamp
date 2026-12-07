#!/usr/bin/env bash
# Build a macOS .app and .dmg for JellyAmp.
set -euo pipefail
cd "$(dirname "$0")/.."

if [[ "$(uname -s)" != "Darwin" ]]; then
    echo "package-macos.sh must run on macOS." >&2
    exit 1
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)"
BUILD_VERSION="${VERSION%%-*}"
APP_NAME="JellyAmp"
BUNDLE_ID="app.jellyamp.desktop"
OUT="dist"
APP="$OUT/$APP_NAME.app"
DMG="$OUT/$APP_NAME-$VERSION.dmg"
IDENTITY="${MACOS_SIGN_IDENTITY:--}"
NOTARY_PROFILE="${NOTARY_PROFILE:-}"

cargo build --release --locked

rm -rf "$APP" "$DMG" "$OUT/$APP_NAME-$VERSION.zip"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"

cp "target/release/jellyamp" "$APP/Contents/MacOS/$APP_NAME"
cp "assets/icon.icns" "$APP/Contents/Resources/icon.icns"
sed -e "s/@VERSION@/$BUILD_VERSION/g" -e "s/@BUNDLE_ID@/$BUNDLE_ID/g" \
    "packaging/macos/Info.plist" > "$APP/Contents/Info.plist"
printf 'APPL????' > "$APP/Contents/PkgInfo"

if [[ "$IDENTITY" == "-" ]]; then
    codesign --force --deep --sign - "$APP"
else
    codesign --force --deep --options runtime --timestamp --sign "$IDENTITY" "$APP"
fi
codesign --verify --deep --strict "$APP"

if [[ -n "$NOTARY_PROFILE" ]]; then
    ditto -c -k --keepParent "$APP" "$OUT/$APP_NAME-$VERSION.zip"
    xcrun notarytool submit "$OUT/$APP_NAME-$VERSION.zip" \
        --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$APP"
    rm -f "$OUT/$APP_NAME-$VERSION.zip"
fi

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
cp -R "$APP" "$STAGE/"
ln -s /Applications "$STAGE/Applications"
hdiutil create -volname "$APP_NAME" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null

if [[ -n "$NOTARY_PROFILE" ]]; then
    xcrun notarytool submit "$DMG" --keychain-profile "$NOTARY_PROFILE" --wait
    xcrun stapler staple "$DMG"
fi

echo "Built $DMG"
