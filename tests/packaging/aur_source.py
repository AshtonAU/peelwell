"""Run the source AUR package step against its declared release."""
import argparse
import os
from pathlib import Path
import re
import subprocess
import tomllib
import tarfile
from tempfile import TemporaryDirectory
from layout import binary_targets, desktop

parser = argparse.ArgumentParser(description=__doc__)
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--require-tag", action="store_true")
mode.add_argument("--pr-base", metavar="COMMIT")
options = parser.parse_args()
root = Path.cwd()
def run(*args, **env):
    subprocess.run(args, check=True, env={**os.environ, **env})

with TemporaryDirectory() as temp:
    scratch = Path(temp)
    # makepkg checks out the declared git tag before calling package(). Use the local
    # object for that tag so a helper introduced after release cannot satisfy the test.
    sources = scratch / "aur-source"
    sources.mkdir()
    recipe = root / "packaging/aur/peelwell/PKGBUILD"
    declared = subprocess.check_output(
        ["bash", "-ec", 'source "$1"; printf "%s" "${source[0]}"', "source", recipe], text=True)
    match = re.fullmatch(r"git\+https://github\.com/AshtonAU/(peelwell)\.git#tag=(v[0-9.]+)", declared)
    assert match, declared
    tag = f"refs/tags/{match[2]}"
    revision = tag
    if subprocess.run(["git", "rev-parse", "--verify", "--quiet", tag], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode:
        if options.require_tag:
            raise SystemExit(f"Source package requires missing tag {tag}.")
        if not options.pr_base:
            print(f"Skipping historical source package: {tag} is absent.")
            raise SystemExit(0)
        # A version bump has a candidate checkout before the release tag exists.
        # A missing tag for the base recipe is still an error.
        base = subprocess.check_output(["git", "show", f"{options.pr_base}:{recipe.relative_to(root)}"], text=True)
        previous = re.search(r"^pkgver=([0-9.]+)$", base, re.MULTILINE)
        version = tomllib.loads((root / "Cargo.toml").read_text())["package"]["version"]
        if (not previous or match[2] != f"v{version}"
                or tuple(map(int, version.split("."))) <= tuple(map(int, previous[1].split(".")))):
            raise SystemExit(f"Source package requires missing tag {tag}.")
        revision = "HEAD"
    print(f"Checking source package from {revision}.", flush=True)
    tree = sources / match[1]
    tree.mkdir()
    snapshot = scratch / "release-source.tar"
    run("git", "archive", "--output", snapshot, revision)
    with tarfile.open(snapshot) as tar:
        tar.extractall(tree, filter="data")
    targets = binary_targets(tree)
    programs = tree / "target/release"
    programs.mkdir(parents=True)
    for name in targets:
        (programs / name).write_text(name)
    aur = scratch / "aur"
    run("bash", "-ec", 'source "$1"; package', "package", recipe, pkgdir=str(aur), srcdir=str(sources))
    assert {p.name for p in (aur / "usr/bin").iterdir()} == targets
    for name in targets:
        assert (aur / "usr/bin" / name).read_text() == name
    for installed_file in desktop:
        assert (aur / "usr/share" / installed_file).read_bytes() == (
            tree / "packaging" / Path(installed_file).name).read_bytes()
    for original in ["LICENSE", "THIRD_PARTY.md", "assets/fonts/OFL.txt", "licenses/CRATES.md"]:
        assert (aur / "usr/share/licenses/peelwell" / Path(original).name).read_bytes() == (
            tree / original).read_bytes()
