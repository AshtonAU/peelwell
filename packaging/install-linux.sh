#!/bin/sh
set -eu

# The binaries live together so the editor can open its companion tools.
cd "$(dirname "$0")/.."
profile=${1:-release}
case "$profile" in
  release) cargo build --locked --release --bins ;;
  debug) cargo build --locked --bins ;;
  *) echo "Choose debug or release." >&2; exit 2 ;;
esac
bindir=${XDG_BIN_HOME:-"$HOME/.local/bin"}
datadir=${XDG_DATA_HOME:-"$HOME/.local/share"}
targetdir=$(cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
sh packaging/stage-linux.sh "$targetdir/$profile" "$bindir" "$datadir"
if command -v update-mime-database >/dev/null; then
  update-mime-database "$datadir/mime"
fi
if command -v update-desktop-database >/dev/null; then
  update-desktop-database "$datadir/applications"
fi
