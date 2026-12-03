#!/bin/sh
set -eu
archive=${1:?release tarball required}
appdir=${2:?AppDir required}
mkdir -p "$appdir/usr"
tar -xf "$archive" -C "$appdir/usr" --strip-components=1
cd "$appdir/usr"
mkdir -p share/doc/peelwell
mv LICENSE THIRD_PARTY.md licenses docs packaging README.md CHANGELOG.md share/doc/peelwell/
rm install.sh uninstall.sh
cd - >/dev/null
ln -s usr/bin/peelwell "$appdir/AppRun"
ln -s usr/share/applications/peelwell.desktop "$appdir/peelwell.desktop"
ln -s usr/share/icons/hicolor/scalable/apps/peelwell.svg "$appdir/peelwell.svg"
ln -s peelwell.svg "$appdir/.DirIcon"
