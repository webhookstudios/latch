#!/bin/sh
# Builds dist/latch_<version>_<arch>.deb from a release build. Needs cargo and dpkg-deb.
#
#   /usr/bin/latch                            the studio UI (fonts and icons built in)
#   /usr/bin/latch-relay                      the headless relay CLI
#   /usr/share/applications/                  the menu entry
#   /usr/share/icons/hicolor/                 the app icon
set -e

ROOT="$(cd "$(dirname "$0")" && pwd)"
PKG=latch
APP_ID=io.github.webhookstudios.Latch
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1 | sed 's/-/~/')"
ARCH="$(dpkg --print-architecture)"

cargo build --release -p latch -p latch-cli --manifest-path "$ROOT/Cargo.toml"

STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
install -d "$STAGE/DEBIAN" "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/icons/hicolor/scalable/apps" "$STAGE/usr/share/icons/hicolor/256x256/apps" \
    "$STAGE/usr/share/doc/$PKG"
install -m 755 "$ROOT/target/release/latch" "$STAGE/usr/bin/latch"
install -m 755 "$ROOT/target/release/latch-relay" "$STAGE/usr/bin/latch-relay"
install -m 644 "$ROOT/packaging/linux/$APP_ID.desktop" "$STAGE/usr/share/applications/"
install -m 644 "$ROOT/packaging/linux/$APP_ID.svg" "$STAGE/usr/share/icons/hicolor/scalable/apps/"
install -m 644 "$ROOT/app/assets/latch-256.png" "$STAGE/usr/share/icons/hicolor/256x256/apps/$APP_ID.png"

cat > "$STAGE/usr/share/doc/$PKG/copyright" <<EOT
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: Latch
Source: https://github.com/webhookstudios/latch

Files: *
Copyright: $(date +%Y) webhookstudios
License: MIT
 On Debian systems, the full text of the MIT license is included in the source repository.

Files: fonts (built into the program)
Copyright: 2023 The Young Serif Project Authors; 2015 The Public Sans Project Authors
License: OFL-1.1

Files: libraries (built into the program)
Copyright: their authors
License: MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause
 Latch bundles open-source Rust crates listed in Cargo.lock.
EOT
chmod 644 "$STAGE/usr/share/doc/$PKG/copyright"

GLIBC="$(objdump -T "$STAGE/usr/bin/latch" "$STAGE/usr/bin/latch-relay" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -Vu | tail -1)"
cat > "$STAGE/DEBIAN/control" <<EOT
Package: $PKG
Version: $VERSION
Architecture: $ARCH
Maintainer: webhookstudios <354619278+webhookstudios@users.noreply.github.com>
Installed-Size: $(du -sk "$STAGE/usr" | cut -f1)
Depends: libc6 (>= $GLIBC), libgcc-s1, libegl1, libxkbcommon0, libwayland-client0 | libx11-xcb1
Recommends: xdg-desktop-portal
Section: devel
Priority: optional
Homepage: https://webhookstudioapps.netlify.app
Description: Build, test, and run webhooks on your own computer
 Latch brings webhook route authoring, signature verification, JSON
 filtering and payload reshaping, local relay capture, and deployment
 exports together in one calm desktop studio and headless CLI (latch-relay).
 .
 Part of the Sedge family of webhookstudios apps.
EOT

mkdir -p "$ROOT/dist"
OUT="$ROOT/dist/${PKG}_${VERSION}_${ARCH}.deb"
dpkg-deb --root-owner-group --build "$STAGE" "$OUT" >/dev/null
echo "Built $OUT"
