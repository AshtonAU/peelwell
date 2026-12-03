#!/bin/bash
# Import an optional Developer ID Application identity on the ephemeral release runner.
set -euo pipefail
keychain="$RUNNER_TEMP/peelwell.keychain-db"
password=$(openssl rand -hex 32)
certificate=$(mktemp)
trap 'rm -f "$certificate"' EXIT
printf '%s' "$MACOS_CERTIFICATE_P12" | base64 -D > "$certificate"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 21600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security import "$certificate" -k "$keychain" -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
security list-keychains -d user -s "$keychain" "$HOME/Library/Keychains/login.keychain-db"
identity=$(security find-identity -v -p codesigning "$keychain" | awk '/Developer ID Application:/ {print $2}')
[[ "$identity" =~ ^[A-F0-9a-f]{40}$ ]] || { echo 'Expected one Developer ID Application identity' >&2; exit 1; }
echo "MACOS_SIGN_IDENTITY=$identity" >> "$GITHUB_ENV"
