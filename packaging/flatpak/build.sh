#!/bin/bash
# Assemble local sources before entering the offline Flatpak build sandbox.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
id=io.github.AshtonAU.Peelwell
mkdir -p "$work/source" dist
bash packaging/flatpak/stage-sources.sh "$work/source"
cp "packaging/flatpak/$id.json" "$work/"
arch=$(flatpak --default-arch)
cache="$PWD/target/flatpak/$arch"
mkdir -p "$cache"
# Rune and crates.io supply distinct packages with identical names and versions.
# Keep Cargo's source namespaces intact; an ordinary vendor directory cannot.
(cd "$work/source" && CARGO_HOME="$cache/cargo" cargo fetch --locked --target "$arch-unknown-linux-gnu")
mkdir -p "$work/source/cargo-home/registry" "$work/source/cargo-home/git"
cp -r "$cache/cargo/registry/"{index,cache} "$work/source/cargo-home/registry/"
cp -r "$cache/cargo/git/db" "$work/source/cargo-home/git/"
python3 packaging/flatpak/compiler-sources.py "$arch" > "$work/rust-sources.json"
flatpak-builder --user --install-deps-from=flathub --force-clean \
  --state-dir="$cache/builder" --repo="$work/repo" "$work/build" "$work/$id.json"
flatpak build-bundle --arch="$arch" --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
  "$work/repo" "dist/$id.flatpak" "$id" master
