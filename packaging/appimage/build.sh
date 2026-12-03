#!/bin/sh
# Build from the tested release archive so companion binaries and notices travel together.
set -eu
archive=$(realpath "${1:?Pass the Linux release tarball}")
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
appdir="$work/AppDir"
mkdir -p dist
sh packaging/appimage/stage.sh "$archive" "$appdir"
packaging/appimage/runtime.sh "$work" "$appdir/usr/share/doc/peelwell/licenses"
mksquashfs "$appdir" "$work/filesystem" -comp zstd -all-root -noappend
image="dist/Peelwell-$(uname -m).AppImage"
cat "$work/runtime" "$work/filesystem" > "$image"
chmod +x "$image"
