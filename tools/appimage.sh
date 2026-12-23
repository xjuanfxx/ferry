#!/usr/bin/env bash
# Builds Ferry's AppImage: one file for almost any Linux, with everything
# Ferry needs inside and nothing to install.
#
#     tools/appimage.sh [output folder]      (default: dist)
#
# Run it on Ubuntu 22.04 (CI does, in a container): a program built there
# runs on that glibc (2.35) and any newer one. It needs cargo and:
#   build-essential pkg-config libfontconfig1-dev curl python3 xz-utils
#   squashfs-tools libxkbcommon-x11-0 libxcursor1 libxi6
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$(realpath -m "${1:-dist}")
TARGET=${CARGO_TARGET_DIR:-target}

ARIA2=3.1.5
ARIA2_SHA=628dc97a0b467e108050e8a454b88ec9e94014605bbc1145a458a9a2de64f119
SEVENZIP=26.06
SEVENZIP_SHA=2b539cf067b2ad48e1baa5093dbaa8818b73542d1222a0ffde9dc5f2922ea62e
# The small program at the start of the file that mounts the rest.
RUNTIME=20251108
RUNTIME_SHA=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

WORK=$(mktemp -d)
trap 'rm -rf -- "$WORK"' EXIT
APP=$WORK/Ferry.AppDir
DOC=$APP/usr/share/doc/ferry
mkdir -p "$APP/usr/bin" "$APP/usr/lib" "$DOC" "$OUT"

# url, sha256, file
get() {
  curl -fsSL --retry 3 -o "$3" "$1"
  echo "$2  $3" | sha256sum -c --quiet
}

cargo build --release --locked
install -m755 "$TARGET/release/ferry" "$APP/usr/bin/ferry"

get "https://github.com/AnInsomniacy/aria2-next/releases/download/v$ARIA2/aria2-next-$ARIA2-linux-x86_64" $ARIA2_SHA "$WORK/aria2-next"
install -m755 "$WORK/aria2-next" "$APP/usr/bin/aria2-next"
curl -fsSL --retry 3 -o "$DOC/ARIA2-NEXT-COPYING.txt" "https://raw.githubusercontent.com/AnInsomniacy/aria2-next/v$ARIA2/COPYING"

get "https://github.com/ip7z/7zip/releases/download/$SEVENZIP/7z${SEVENZIP/./}-linux-x64.tar.xz" $SEVENZIP_SHA "$WORK/7z.tar.xz"
mkdir "$WORK/7z"
tar -xf "$WORK/7z.tar.xz" -C "$WORK/7z"
install -m755 "$WORK/7z/7zzs" "$APP/usr/bin/7zz" # the one that needs no libraries
cp "$WORK/7z/License.txt" "$DOC/7-ZIP-LICENSE.txt"

# Used only where the system doesn't have them (sys/linux/appimage.rs).
for lib in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1 libXrender.so.1 libXfixes.so.3 libXcursor.so.1 libXext.so.6 libXi.so.6; do
  file=$(realpath "/usr/lib/x86_64-linux-gnu/$lib")
  install -m644 "$file" "$APP/usr/lib/$lib"
  # Old packages are listed under /lib, newer ones under /usr/lib.
  pkg=$( (dpkg -S "$file" || dpkg -S "${file#/usr}") 2>/dev/null | head -1 | cut -d: -f1)
  cp "/usr/share/doc/$pkg/copyright" "$DOC/$pkg-LICENSE.txt"
done

cp LICENSE "$DOC/LICENSE.txt"
cp assets/fonts/*-LICENSE.txt "$DOC/"
python3 tools/third_party.py "$DOC/THIRD-PARTY-LICENSES.txt" x86_64-unknown-linux-gnu
curl -fsSL --retry 3 -o "$DOC/APPIMAGE-RUNTIME-LICENSE.txt" "https://raw.githubusercontent.com/AppImage/type2-runtime/$RUNTIME/LICENSE"
cat > "$DOC/NOTICE.txt" <<TXT
This file carries other programs next to Ferry, each under its own licence:

aria2-next $ARIA2, GNU GPL version 2 or later (ARIA2-NEXT-COPYING.txt)
  https://github.com/AnInsomniacy/aria2-next/tree/v$ARIA2
7-Zip $SEVENZIP, GNU LGPL and the unRAR restriction (7-ZIP-LICENSE.txt)
  https://github.com/ip7z/7zip/tree/$SEVENZIP
AppImage type 2 runtime $RUNTIME, MIT (APPIMAGE-RUNTIME-LICENSE.txt), which
  includes libfuse (GNU LGPL 2.1), squashfuse, zstd, zlib and musl
  https://github.com/AppImage/type2-runtime/tree/$RUNTIME
Libraries from Ubuntu 22.04, unchanged: see the other files here.
  https://packages.ubuntu.com/jammy/
TXT

ID=io.github.xjuanfxx.Ferry
cp assets/logo-256.png "$APP/$ID.png"
ln -s "$ID.png" "$APP/.DirIcon"
# Not a link: the system would show the program as "AppRun".
printf '#!/bin/sh\nexec "${0%%/*}/usr/bin/ferry" "$@"\n' > "$APP/AppRun"
chmod 755 "$APP/AppRun"
cat > "$APP/$ID.desktop" <<TXT
[Desktop Entry]
Type=Application
Name=Ferry
GenericName=Download manager
GenericName[es]=Gestor de descargas
Exec=ferry %U
Icon=$ID
Terminal=false
Categories=Network;FileTransfer;
MimeType=x-scheme-handler/magnet;application/x-bittorrent;
StartupWMClass=$ID
TXT

get "https://github.com/AppImage/type2-runtime/releases/download/$RUNTIME/runtime-x86_64" $RUNTIME_SHA "$WORK/runtime"
mksquashfs "$APP" "$WORK/fs" -root-owned -noappend -no-progress -quiet -comp zstd -Xcompression-level 19
cat "$WORK/runtime" "$WORK/fs" > "$OUT/Ferry-x86_64.AppImage"
chmod 755 "$OUT/Ferry-x86_64.AppImage"
ls -l "$OUT/Ferry-x86_64.AppImage"
