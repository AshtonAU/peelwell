#!/bin/sh
# Install a compiled Linux build, including the companion programs opened by the editor.
set -eu
cd "$(dirname "$0")/.."
programs=${1:?compiled binary directory required}
bindir=${2:?binary destination required}
datadir=${3:?data destination required}
for program in peelwell peelwell-device peelwell-order peelwell-layers peelwell-mcp; do
  install -Dm755 "$programs/$program" "$bindir/$program"
done
install -Dm644 packaging/peelwell.svg "$datadir/icons/hicolor/scalable/apps/peelwell.svg"
install -Dm644 packaging/peelwell.desktop "$datadir/applications/peelwell.desktop"
install -Dm644 packaging/peelwell-project.xml "$datadir/mime/packages/peelwell-project.xml"
install -Dm644 packaging/io.github.AshtonAU.Peelwell.metainfo.xml "$datadir/metainfo/io.github.AshtonAU.Peelwell.metainfo.xml"
install -Dm644 -t "$datadir/licenses/peelwell" LICENSE THIRD_PARTY.md assets/fonts/OFL.txt licenses/CRATES.md
