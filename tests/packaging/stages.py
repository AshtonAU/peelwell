"""Exercise the offline, unprivileged source and installed layouts used by the recipes."""
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tarfile
import hashlib
import shutil
from layout import binary_targets, desktop

scratch, deps, build_script, cargo_out = map(Path, sys.argv[1:])
root = Path.cwd()


def run(*args, cwd=root, **env):
    subprocess.run(args, check=True, cwd=cwd, env={**os.environ, **env})


stage = scratch / "source"
stage.mkdir()
run("bash", "packaging/flatpak/stage-sources.sh", stage)
manifest_path = Path("packaging/flatpak/io.github.AshtonAU.Peelwell.json")
assert (stage / manifest_path).read_bytes() == manifest_path.read_bytes()
manifest = json.loads((stage / manifest_path).read_text())


bins = sorted(binary_targets(root))


def validate_frozen_build(source, commands):
    for name in ("Cargo.toml", "Cargo.lock"):
        if not (source / name).is_file() or (source / name).read_bytes() != (root / name).read_bytes():
            raise ValueError(f"missing or changed {name}")
    if binary_targets(source) != set(bins):
        raise ValueError("a staged binary target is missing")
    # The release job executes this manifest in the offline SDK. Validate the
    # target selection before substituting small executables in the layout test.
    builds = []
    for cmd in commands:
        args = shlex.split(cmd)
        if "cargo" in args:
            builds.append(args[args.index("cargo") + 1:])
    if len(builds) != 1 or builds[0][:1] != ["build"] or sorted(builds[0][1:]) != ["--bins", "--frozen", "--release"]:
        raise ValueError("the offline release must build every binary target")


commands = manifest["modules"][0]["build-commands"]
validate_frozen_build(stage, commands)


def rejected_build(commands, expected):
    try:
        validate_frozen_build(stage, commands)
    except ValueError as err:
        assert expected in str(err), err
    else:
        raise AssertionError(f"staging accepted {expected}")


lockfile = stage / "Cargo.lock"
lockfile.rename(scratch / "saved-lock")
rejected_build(commands, "Cargo.lock")
(scratch / "saved-lock").rename(lockfile)
rejected_build([cmd.replace("--bins", "--bin peelwell") for cmd in commands], "every binary target")
companion = next((stage / "src/bin").glob("*.rs"))
companion.rename(scratch / "saved-target")
rejected_build(commands, "staged binary target")
(scratch / "saved-target").rename(companion)

out = scratch / "out"
out.mkdir()
run(build_script, cwd=stage, OUT_DIR=str(out), CARGO_MANIFEST_DIR=str(stage))
for generated in cargo_out.rglob("*"):
    if generated.is_file():
        assert (out / generated.relative_to(cargo_out)).read_bytes() == generated.read_bytes(), generated

# rustc's dep-info names expanded macro inputs, including the raw!/packed! font macros.
# Also check literal includes in platform- or feature-gated modules not built on this host.
inputs = set()
for d in deps.glob("peelwell[-_]*.d"):
    for line in d.read_text().splitlines():
        if not line.endswith(":"):
            continue
        path = Path(line[:-1].replace(r"\ ", " "))
        if path.is_absolute():
            # OUT_DIR was regenerated above. Compiler dependencies outside the
            # checkout, such as registry crates, are supplied by Cargo.
            if path.is_relative_to(deps.parent / "build") or not path.is_relative_to(root):
                continue
            path = path.relative_to(root)
        inputs.add(path)
for source in Path("src").rglob("*.rs"):
    for literal in re.findall(r'\binclude(?:_str|_bytes|_dir)?!\s*\(\s*"([^"]+)"', source.read_text()):
        if literal.startswith("$CARGO_MANIFEST_DIR/"):
            inputs.add(Path(literal.removeprefix("$CARGO_MANIFEST_DIR/")))
        elif literal.startswith("$OUT_DIR/"):
            # Compared against the real build script's output above.
            assert (out / literal.removeprefix("$OUT_DIR/")).exists(), literal
        else:
            inputs.add(source.parent / literal)
assert inputs
for source in inputs:
    if source.is_dir():
        assert (stage / source).is_dir(), source
        for child in source.rglob("*"):
            if child.is_file():
                assert (stage / child).read_bytes() == child.read_bytes(), child
    else:
        assert (stage / source).read_bytes() == source.read_bytes(), source

# The source install, tarball and AUR source build compile the full checkout. Flatpak
# builds the staged checkout. Run the actual install steps with identifiable executables.
programs = stage / "target/release"
programs.mkdir(parents=True)
for name in bins:
    (programs / name).write_text(name)

native = scratch / "native"
run("sh", "packaging/stage-linux.sh", programs, native / "bin", native / "share", cwd=stage)
for name in bins:
    assert (native / "bin" / name).read_text() == name
for path in desktop:
    assert (native / "share" / path).stat().st_size
for path in ["LICENSE", "THIRD_PARTY.md", "assets/fonts/OFL.txt", "licenses/CRATES.md"]:
    assert (native / "share/licenses/peelwell" / Path(path).name).read_bytes() == Path(path).read_bytes()

flatpak = scratch / "flatpak"
for command in commands:
    if "cargo build" not in command and "compiler/" not in command:
        run("sh", "-ec", command.replace("/app/", str(flatpak) + "/"), cwd=stage)

def same_install(path):
    for relative in native.rglob("*"):
        if relative.is_file():
            assert (path / relative.relative_to(native)).read_bytes() == relative.read_bytes(), relative

recipe = root / "packaging/aur/peelwell-bin/PKGBUILD"
archive_name = subprocess.check_output(
    ["bash", "-ec", 'source "$1"; basename "${source[0]}"', "recipe", recipe], text=True).strip()
version = archive_name.removesuffix(".tar.gz")
archive_tree = scratch / version
run("sh", "packaging/stage-release.sh", programs, archive_tree)
same_install(archive_tree)
installed = scratch / "user"
run("sh", archive_tree / "install.sh", XDG_BIN_HOME=str(installed / "bin"), XDG_DATA_HOME=str(installed / "share"))
same_install(installed)
archive = scratch / (version + ".tar.gz")
with tarfile.open(archive, "w:gz") as tar:
    tar.add(archive_tree, arcname=version)
appdir = scratch / "AppDir"
run("sh", "packaging/appimage/stage.sh", archive, appdir)
same_install(appdir / "usr")
assert (appdir / "AppRun").read_text() == "peelwell"
readme = appdir / "usr/share/doc/peelwell/README.md"
order_guide = re.search(r"\[Order commands\]\(([^)]+)\)", readme.read_text())
assert order_guide and (readme.parent / order_guide[1]).read_bytes() == (root / "packaging/Order-tools.md").read_bytes()

sources = scratch / "aur-binary"
sources.mkdir()
shutil.copy2(archive, sources / archive_name)
checksum = sources / (archive_name + ".sha256")
checksum.write_text(f"{'0' * 64}  {archive_name}\n")
binary_dest = scratch / "peelwell-bin"
prepare = ["bash", "-ec", 'source "$1"; prepare', "prepare", recipe]
env = {**os.environ, "srcdir": str(sources), "pkgdir": str(binary_dest)}
bad = subprocess.run(prepare, env=env, capture_output=True)
assert bad.returncode and b"FAILED" in bad.stdout and not (sources / version).exists()
checksum.write_text(f"{hashlib.sha256(archive.read_bytes()).hexdigest()}  {archive_name}\n")
subprocess.run(prepare, check=True, env=env)
run("bash", "-ec", 'source "$1"; package', "package", recipe, pkgdir=str(binary_dest), srcdir=str(sources))
same_install(binary_dest / "usr")

for name in bins:
    assert (flatpak / "bin" / name).read_text() == name
assert (flatpak / "share/mime/packages/io.github.AshtonAU.Peelwell.xml").is_file()
assert "io.github.AshtonAU.Peelwell.desktop" in (flatpak / "share" / desktop[2]).read_text()
for relative in [desktop[0], desktop[1], "licenses/peelwell/CRATES.md"]:
    assert (flatpak / "share" / relative).read_bytes() == (native / "share" / relative).read_bytes()

run(sys.executable, "-B", "tests/packaging/aur_versions.py", scratch / "aur-versions")
