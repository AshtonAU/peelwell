"""Inputs shared by the Linux packaging checks."""
from pathlib import Path
import tomllib


def binary_targets(source):
    cargo = tomllib.loads((source / "Cargo.toml").read_text())
    targets = {target["name"]: source / target["path"] for target in cargo.get("bin", [])}
    if cargo["package"].get("autobins", True):
        if (main := source / "src/main.rs").is_file():
            targets.setdefault(cargo["package"]["name"], main)
        for companion in (source / "src/bin").iterdir():
            if companion.suffix == ".rs":
                targets.setdefault(companion.stem, companion)
            elif (entry := companion / "main.rs").is_file():
                targets.setdefault(companion.name, entry)
    return {name for name, path in targets.items() if path.is_file()}


desktop = ["applications/peelwell.desktop", "icons/hicolor/scalable/apps/peelwell.svg",
           "metainfo/io.github.AshtonAU.Peelwell.metainfo.xml", "mime/packages/peelwell-project.xml"]
