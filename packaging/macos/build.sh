#!/bin/bash
# Run on macOS with Xcode command line tools and librsvg.
set -euo pipefail
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=13.0
version=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["packages"][0]["version"])')
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
app="$stage/volume/Peelwell.app"
bin="$app/Contents/MacOS"
res="$app/Contents/Resources"
mkdir -p "$bin" "$res/licenses" "$stage/Peelwell.iconset" dist
targetdir=$(cargo metadata --locked --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')
for arch in aarch64 x86_64; do
  cargo build --locked --release --bins --target "$arch-apple-darwin"
done
identity=${MACOS_SIGN_IDENTITY:--}
sign=(--force --sign "$identity")
if [[ "$identity" != "-" ]]; then sign+=(--options runtime --timestamp); fi
for program in peelwell peelwell-layers peelwell-device peelwell-order peelwell-mcp; do
  lipo -create "$targetdir"/{aarch64,x86_64}-apple-darwin/release/"$program" -output "$bin/$program"
  lipo -verify_arch arm64 x86_64 "$bin/$program"
  codesign "${sign[@]}" "$bin/$program"
done
cp packaging/macos/Info.plist "$app/Contents/"
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$version" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"
for size in 16 32 128 256 512; do
  for scale in 1 2; do
    suffix=""; if [[ "$scale" == 2 ]]; then suffix="@2x"; fi
    rsvg-convert -w "$((size * scale))" -h "$((size * scale))" packaging/peelwell.svg \
      -o "$stage/Peelwell.iconset/icon_${size}x${size}${suffix}.png"
  done
done
iconutil -c icns "$stage/Peelwell.iconset" -o "$res/Peelwell.icns"
cp LICENSE THIRD_PARTY.md README.md "$res/"
cp assets/fonts/OFL.txt licenses/CRATES.md "$res/licenses/"
codesign "${sign[@]}" "$app"
codesign --verify --deep --strict "$app"
# Exercise the installed layout with no adapter access.
mkdir "$stage/home"
env -u XDG_CONFIG_HOME -u XDG_STATE_HOME -u XDG_DATA_HOME HOME="$stage/home" PEELWELL_SIMULATED_PRINTER=ok \
  "$bin/peelwell-device" models --markdown > "$stage/catalogue.md"
cmp "$stage/catalogue.md" docs/compatibility.md
python3 packaging/check-window.py "$bin/peelwell"
ln -s /Applications "$stage/volume/Applications"
dmg="dist/Peelwell-$version-macos-universal.dmg"
hdiutil create -ov -srcfolder "$stage/volume" -volname Peelwell -format UDZO "$dmg"
if [[ "$identity" != "-" ]]; then codesign "${sign[@]}" "$dmg"; fi
hdiutil verify "$dmg"
