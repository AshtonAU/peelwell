"""Resolve the project's pinned compiler archives for an offline SDK build."""
import json
import sys
import tomllib
from pathlib import Path
from urllib.request import urlopen

arch = sys.argv[1]
if arch not in {"x86_64", "aarch64"}:
    sys.exit(f"Unsupported Flatpak architecture: {arch}")
target = f"{arch}-unknown-linux-gnu"
version = tomllib.loads(Path("rust-toolchain.toml").read_text())["toolchain"]["channel"]
with urlopen(f"https://static.rust-lang.org/dist/channel-rust-{version}.toml", timeout=60) as response:
    manifest = tomllib.load(response)

sources = []
for name in ("rustc", "cargo", "rust-std"):
    archive = manifest["pkg"][name]["target"][target]
    sources.append({
        "type": "archive",
        "url": archive["xz_url"],
        "sha256": archive["xz_hash"],
        "dest": f"compiler/{name}",
    })
json.dump(sources, sys.stdout, indent=2)
