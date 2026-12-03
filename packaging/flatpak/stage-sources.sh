#!/bin/bash
# Collect the offline build inputs in an existing staging directory.
set -euo pipefail
cd "$(dirname "$0")/../.."
cp -r Cargo.toml Cargo.lock build.rs README.md LICENSE THIRD_PARTY.md rust-toolchain.toml assets docs i18n licenses packaging src tests "${1:?staging directory required}/"
