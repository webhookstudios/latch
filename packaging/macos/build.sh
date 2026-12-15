#!/usr/bin/env bash
# Builds dist/Latch.app and a universal .dmg on a Mac (Apple Silicon and Intel).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
APP="$ROOT/dist/Latch.app"

for target in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release -p latch -p latch-cli --target "$target"
done

rm -rf "$ROOT/dist"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/licenses"
lipo -create -output "$APP/Contents/MacOS/latch" \
    target/aarch64-apple-darwin/release/latch target/x86_64-apple-darwin/release/latch
lipo -create -output "$APP/Contents/MacOS/latch-relay" \
    target/aarch64-apple-darwin/release/latch-relay target/x86_64-apple-darwin/release/latch-relay
cp LICENSE "$APP/Contents/Resources/licenses/Latch-MIT.txt"

ICONS="$(mktemp -d)/latch.iconset"
mkdir -p "$ICONS"
for size in 16 32 128 256 512; do
    sips -z $size $size packaging/icons/1024x1024.png --out "$ICONS/icon_${size}x${size}.png" >/dev/null
    sips -z $((size * 2)) $((size * 2)) packaging/icons/1024x1024.png --out "$ICONS/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$ICONS" -o "$APP/Contents/Resources/latch.icns"

NEEDS="$(otool -arch all -l "$APP/Contents/MacOS/latch" "$APP/Contents/MacOS/latch-relay" | awk '
    $1 == "cmd" {kind = $2}
    kind == "LC_BUILD_VERSION" && $1 == "minos" {print $2}
    kind == "LC_VERSION_MIN_MACOSX" && $1 == "version" {print $2}' | sort -t. -k1,1n -k2,2n | tail -1)"
[ -n "$NEEDS" ] || NEEDS="11.0"

cat >"$APP/Contents/Info.plist" <<EOT
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>Latch</string>
  <key>CFBundleDisplayName</key><string>Latch</string>
  <key>CFBundleIdentifier</key><string>io.github.webhookstudios.Latch</string>
  <key>CFBundleExecutable</key><string>latch</string>
  <key>CFBundleIconFile</key><string>latch</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${VERSION%%-*}</string>
  <key>CFBundleVersion</key><string>${VERSION%%-*}</string>
  <key>LSMinimumSystemVersion</key><string>$NEEDS</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>CFBundleDocumentTypes</key>
  <array>
    <dict>
      <key>CFBundleTypeName</key><string>TOML Document</string>
      <key>CFBundleTypeRole</key><string>Editor</string>
      <key>LSHandlerRank</key><string>Alternate</string>
      <key>CFBundleTypeExtensions</key>
      <array>
        <string>toml</string>
      </array>
    </dict>
  </array>
</dict></plist>
EOT
plutil -lint "$APP/Contents/Info.plist"
codesign --force --sign - "$APP/Contents/MacOS/latch-relay"
codesign --force --sign - "$APP"

DISK="$(mktemp -d)"
cp -R "$APP" "$DISK/"
ln -s /Applications "$DISK/Applications"
hdiutil create -volname Latch -srcfolder "$DISK" -ov -format UDZO \
    "$ROOT/dist/Latch-$VERSION-macos-universal.dmg" >/dev/null
echo "Built dist/Latch-$VERSION-macos-universal.dmg (needs macOS $NEEDS or newer)"
