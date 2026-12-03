"""Exercise source selection without release tags in the checkout running the suite."""
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

from layout import binary_targets, desktop

root = Path.cwd()
repo = Path(sys.argv[1])
repo.mkdir()
recipe = Path("packaging/aur/peelwell/PKGBUILD")
for path in [recipe, Path("Cargo.toml"), *[Path("packaging") / Path(p).name for p in desktop],
             *map(Path, ["LICENSE", "THIRD_PARTY.md", "assets/fonts/OFL.txt", "licenses/CRATES.md"])]:
    (repo / path).parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(root / path, repo / path)
for name in binary_targets(root):
    path = repo / ("src/main.rs" if name == "peelwell" else f"src/bin/{name}.rs")
    path.parent.mkdir(parents=True, exist_ok=True)
    path.touch()

def git(*args):
    return subprocess.check_output(["git", *args], cwd=repo, text=True).strip()

def check(args, expected, source):
    result = subprocess.run([sys.executable, "-B", root / "tests/packaging/aur_source.py", *args],
                            cwd=repo, capture_output=True, text=True)
    assert result.returncode == expected, result
    assert source in result.stdout + result.stderr, result

git("init", "-q")
git("add", ".")
git("-c", "user.name=Packaging", "-c", "user.email=fixture@invalid", "commit", "-qm", "Initial version")
base = git("rev-parse", "HEAD")
version = tomllib.loads((repo / "Cargo.toml").read_text())["package"]["version"]
git("tag", "v" + version)
candidate = version.rsplit(".", 1)[0] + "." + str(int(version.rsplit(".", 1)[1]) + 1)
for path, key in [(repo / recipe, f"pkgver={version}"), (repo / "Cargo.toml", f'version = "{version}"')]:
    path.write_text(path.read_text().replace(key, key.replace(version, candidate), 1))
git("-c", "user.name=Packaging", "-c", "user.email=fixture@invalid", "commit", "-qam", "Next version")
check(["--pr-base", base], 0, "from HEAD")
check(["--require-tag"], 1, f"missing tag refs/tags/v{candidate}")
check(["--pr-base", "HEAD"], 1, f"missing tag refs/tags/v{candidate}")
git("tag", "v" + candidate)
# Both tag-based invocations would fail if they archived the newer broken checkout.
git("rm", "-q", "LICENSE")
git("-c", "user.name=Packaging", "-c", "user.email=fixture@invalid", "commit", "-qm", "Remove licence in checkout")
for args in (["--pr-base", base], ["--require-tag"]):
    check(args, 0, f"from refs/tags/v{candidate}")
