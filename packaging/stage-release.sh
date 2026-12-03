#!/bin/sh
# Assemble the Linux archive from already-built binaries.
set -eu
cd "$(dirname "$0")/.."
programs=${1:?compiled binary directory required}
root=${2:?archive root required}
sh packaging/stage-linux.sh "$programs" "$root/bin" "$root/share"
ln "$root/share/licenses/peelwell/LICENSE" "$root/LICENSE"
ln "$root/share/licenses/peelwell/THIRD_PARTY.md" "$root/THIRD_PARTY.md"
mkdir -p "$root/licenses"
ln "$root/share/licenses/peelwell/OFL.txt" "$root/licenses/OFL.txt"
ln "$root/share/licenses/peelwell/CRATES.md" "$root/licenses/CRATES.md"
install -Dm644 README.md "$root/README.md"
# Keep the guides and screenshots readable from the extracted README.
for document in docs/*.md docs/screenshots/*.png packaging/Order-tools.md; do
  install -Dm644 "$document" "$root/$document"
done
cat > "$root/install.sh" <<'EOF'
#!/bin/sh
set -eu
# Installs Peelwell for the current user. Nothing outside your home directory changes.
cd "$(dirname "$0")"
bindir=${XDG_BIN_HOME:-"$HOME/.local/bin"}
datadir=${XDG_DATA_HOME:-"$HOME/.local/share"}
for program in bin/*; do
  install -Dm755 "$program" "$bindir/$(basename "$program")"
done
install -Dm644 share/icons/hicolor/scalable/apps/peelwell.svg "$datadir/icons/hicolor/scalable/apps/peelwell.svg"
install -Dm644 share/applications/peelwell.desktop "$datadir/applications/peelwell.desktop"
install -Dm644 share/mime/packages/peelwell-project.xml "$datadir/mime/packages/peelwell-project.xml"
install -Dm644 share/metainfo/io.github.AshtonAU.Peelwell.metainfo.xml "$datadir/metainfo/io.github.AshtonAU.Peelwell.metainfo.xml"
install -Dm644 -t "$datadir/licenses/peelwell" share/licenses/peelwell/*
command -v update-mime-database >/dev/null && update-mime-database "$datadir/mime" || true
command -v update-desktop-database >/dev/null && update-desktop-database "$datadir/applications" || true
echo "Installed Peelwell to $bindir. Make sure it is on your PATH."
EOF
chmod 755 "$root/install.sh"
cat > "$root/uninstall.sh" <<'EOF'
#!/bin/sh
set -eu
# Removes the programs and menu entry install.sh added. Your designs, settings, library and
# assets stay where they are.
bindir=${XDG_BIN_HOME:-"$HOME/.local/bin"}
datadir=${XDG_DATA_HOME:-"$HOME/.local/share"}
for program in peelwell peelwell-device peelwell-order peelwell-layers peelwell-mcp; do
  rm -f "$bindir/$program"
done
rm -f "$datadir/icons/hicolor/scalable/apps/peelwell.svg" \
  "$datadir/applications/peelwell.desktop" \
  "$datadir/metainfo/io.github.AshtonAU.Peelwell.metainfo.xml" \
  "$datadir/mime/packages/peelwell-project.xml"
for notice in LICENSE THIRD_PARTY.md OFL.txt CRATES.md; do
  rm -f "$datadir/licenses/peelwell/$notice"
done
command -v update-mime-database >/dev/null && update-mime-database "$datadir/mime" || true
command -v update-desktop-database >/dev/null && update-desktop-database "$datadir/applications" || true
echo "Removed Peelwell's programs and menu entry. Designs, settings and assets were kept."
EOF
chmod 755 "$root/uninstall.sh"
install -Dm644 CHANGELOG.md "$root/CHANGELOG.md"
