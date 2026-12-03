#!/bin/sh
set -eu

# Builds a self-contained Linux tarball in dist/. Nothing is uploaded or published.
cd "$(dirname "$0")/.."
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
targetdir=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
for recipe in packaging/aur/*/PKGBUILD; do
  grep -Fqx "pkgver=$version" "$recipe" && grep -Fq "pkgver = $version" "${recipe%/*}/.SRCINFO" || {
    echo "Update the version in $recipe and its .SRCINFO to $version." >&2
    exit 1
  }
done
grep -Fq "peelwell-$version-linux-x86_64.tar.gz" README.md || {
  echo "Update the Linux package filename in README.md to version $version." >&2
  exit 1
}
arch=$(uname -m)
name="peelwell-$version-linux-$arch"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/home"
export CARGO_HOME=${CARGO_HOME:-"$HOME/.cargo"}
export RUSTUP_HOME=${RUSTUP_HOME:-"$HOME/.rustup"}
export HOME="$stage/home"
unset XDG_CONFIG_HOME XDG_STATE_HOME XDG_DATA_HOME
cargo test --locked --quiet
cargo build --locked --release --bins

# The published compatibility table must match this build.
"$targetdir/release/peelwell-device" models --markdown | cmp -s - docs/compatibility.md || {
  echo "docs/compatibility.md is out of date. Regenerate it with: cargo run --bin peelwell-device -- models --markdown > docs/compatibility.md" >&2
  exit 1
}

# Every compiled crate's licence ships with the build, so the notices must match Cargo.lock.
{ cargo about generate licenses/about.hbs -o "$stage/CRATES.md" && cmp -s "$stage/CRATES.md" licenses/CRATES.md; } || {
  echo "licenses/CRATES.md is out of date or cargo-about is missing. Use the pinned cargo-about version in .github/workflows/ci.yml." >&2
  echo "Then regenerate with: cargo about generate licenses/about.hbs -o licenses/CRATES.md" >&2
  exit 1
}

root="$stage/$name"
sh packaging/stage-release.sh "$targetdir/release" "$root"
mkdir -p dist
tar -C "$stage" --owner=0 --group=0 --numeric-owner -czf "dist/$name.tar.gz" "$name"
# Publish the checksum beside the archive: Settings ▸ About refuses to install an update
# whose archive has no matching <archive>.sha256 (or SHA256SUMS) asset.
(cd dist && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "dist/$name.tar.gz"
echo "dist/$name.tar.gz.sha256"
