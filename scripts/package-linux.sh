#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

VERSION="${1:-}"
BIN_PATH="${2:-target/release/kassette}"

if [ -z "$VERSION" ]; then
    VERSION="$(awk '
        /^\[workspace\.package\]/ { in_ws=1; next }
        /^\[/ { in_ws=0 }
        in_ws && /^version[[:space:]]*=/ {
            gsub(/.*=[[:space:]]*"|".*/, "")
            print
            exit
        }
    ' Cargo.toml)"
fi
VERSION="${VERSION#v}"

if [ -z "$VERSION" ]; then
    echo "Error: could not determine version from Cargo.toml or argument" >&2
    exit 1
fi

if [ ! -f "$BIN_PATH" ]; then
    echo "Error: binary not found at $BIN_PATH" >&2
    exit 1
fi

DIST_DIR="$REPO_ROOT/dist"
mkdir -p "$DIST_DIR"

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "$WORK_DIR"' EXIT

STRIPPED_BIN="$WORK_DIR/kassette"
cp "$BIN_PATH" "$STRIPPED_BIN"
chmod 0755 "$STRIPPED_BIN"
if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "$STRIPPED_BIN"
fi

# --- 1. Build .deb package ---
DEB_ARCH="amd64"
if command -v dpkg >/dev/null 2>&1; then
    DEB_ARCH="$(dpkg --print-architecture)"
fi

DEB_ROOT="$WORK_DIR/deb-root"
mkdir -p \
    "$DEB_ROOT/DEBIAN" \
    "$DEB_ROOT/usr/bin" \
    "$DEB_ROOT/usr/share/applications" \
    "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps" \
    "$DEB_ROOT/usr/share/doc/kassette"

install -m 0755 "$STRIPPED_BIN" "$DEB_ROOT/usr/bin/kassette"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.desktop" "$DEB_ROOT/usr/share/applications/kassette.desktop"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.png" "$DEB_ROOT/usr/share/icons/hicolor/256x256/apps/kassette.png"

for doc in README.md LICENSE-MIT LICENSE-APACHE; do
    if [ -f "$REPO_ROOT/$doc" ]; then
        install -m 0644 "$REPO_ROOT/$doc" "$DEB_ROOT/usr/share/doc/kassette/$doc"
    fi
done

SHLIB_DEPENDS=""
if command -v dpkg-shlibdeps >/dev/null 2>&1; then
    SHLIB_WORK="$WORK_DIR/shlib"
    mkdir -p "$SHLIB_WORK/debian"
    cat > "$SHLIB_WORK/debian/control" <<EOF
Source: kassette
Maintainer: stargate91 <https://github.com/stargate91/kassette>

Package: kassette
Architecture: $DEB_ARCH
Description: Desktop music player and library manager
EOF
    if SHLIB_OUT="$(cd "$SHLIB_WORK" && dpkg-shlibdeps -O "$STRIPPED_BIN" 2>/dev/null)"; then
        SHLIB_DEPENDS="$(printf '%s\n' "$SHLIB_OUT" | sed -n 's/^shlibs:Depends=//p' | head -n 1)"
    fi
fi

if [ -z "$SHLIB_DEPENDS" ]; then
    SHLIB_DEPENDS="libc6, libasound2 | libasound2t64, libgtk-3-0 | libgtk-3-0t64, libssl3 | libssl3t64, libgl1, libxkbcommon0"
fi

INSTALLED_SIZE="$(du -sk "$DEB_ROOT" | awk '{print $1}')"
cat > "$DEB_ROOT/DEBIAN/control" <<EOF
Package: kassette
Version: $VERSION
Section: sound
Priority: optional
Architecture: $DEB_ARCH
Installed-Size: $INSTALLED_SIZE
Depends: $SHLIB_DEPENDS
Recommends: ffmpeg
Maintainer: stargate91 <https://github.com/stargate91/kassette>
Homepage: https://github.com/stargate91/kassette
Description: Local-first desktop music player and library manager
 Fast native audio workstation for local FLAC, MP3, Ogg, Opus, WAV, AAC,
 and M4A collections built in Rust with egui and cpal/wasapi.
EOF

DEB_OUT="$DIST_DIR/kassette-v${VERSION}-linux-${DEB_ARCH}.deb"
rm -f "$DEB_OUT"
dpkg-deb --root-owner-group --build "$DEB_ROOT" "$DEB_OUT"
echo "Created $DEB_OUT"

# --- 2. Build .AppImage package ---
APPDIR="$WORK_DIR/Kassette.AppDir"
mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/share/applications" \
    "$APPDIR/usr/share/icons/hicolor/256x256/apps"

install -m 0755 "$STRIPPED_BIN" "$APPDIR/usr/bin/kassette"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.desktop" "$APPDIR/usr/share/applications/kassette.desktop"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.png" "$APPDIR/usr/share/icons/hicolor/256x256/apps/kassette.png"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.desktop" "$APPDIR/kassette.desktop"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.png" "$APPDIR/kassette.png"
install -m 0644 "$REPO_ROOT/packaging/linux/kassette.png" "$APPDIR/.DirIcon"

cat > "$APPDIR/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export PATH="$HERE/usr/bin:$PATH"
exec "$HERE/usr/bin/kassette" "$@"
EOF
chmod 0755 "$APPDIR/AppRun"

APPIMAGETOOL_BIN="${APPIMAGETOOL:-}"
if [ -z "$APPIMAGETOOL_BIN" ]; then
    if command -v appimagetool >/dev/null 2>&1; then
        APPIMAGETOOL_BIN="$(command -v appimagetool)"
    else
        APPIMAGETOOL_BIN="$WORK_DIR/appimagetool-x86_64.AppImage"
        echo "Downloading appimagetool..."
        wget -q -O "$APPIMAGETOOL_BIN" "https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage"
        chmod 0755 "$APPIMAGETOOL_BIN"
    fi
fi

APPIMAGE_ARCH="$(uname -m)"
APPIMAGE_OUT="$DIST_DIR/kassette-v${VERSION}-linux-${APPIMAGE_ARCH}.AppImage"
rm -f "$APPIMAGE_OUT"
ARCH="$APPIMAGE_ARCH" "$APPIMAGETOOL_BIN" --appimage-extract-and-run "$APPDIR" "$APPIMAGE_OUT"
chmod 0755 "$APPIMAGE_OUT"
echo "Created $APPIMAGE_OUT"

