"""Check that a packaged Peelwell renders its initial window using only temporary storage."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    executable = Path(sys.argv[1]).resolve(strict=True)
    with tempfile.TemporaryDirectory() as stage:
        home = Path(stage)
        script = home / "steps.json"
        tree = home / "tree.json"
        script.write_text('[{"t":0.5,"type":"mark","name":"ready"}]', encoding="utf-8")
        env = os.environ.copy()
        for key in ("XDG_CONFIG_HOME", "XDG_STATE_HOME", "XDG_DATA_HOME"):
            env.pop(key, None)
        env.update(
            HOME=stage, USERPROFILE=stage,
            APPDATA=str(home / "Roaming"),
            LOCALAPPDATA=str(home / "Local"),
            PEELWELL_CONTROL_SOCKET=str(home / "control.sock"),
            PEELWELL_SIMULATED_PRINTER="ok",
        )
        subprocess.run(
            [executable, "--script", script, "--at", "mark:ready", "--tree", tree,
             "--size", "1240x820"],
            cwd=stage, env=env, check=True, timeout=120,
        )
        elements = json.loads(tree.read_text(encoding="utf-8"))["elements"]
        if not any(element.get("key") == "library-root" for element in elements):
            raise SystemExit("Packaged application did not open the library")


if __name__ == "__main__":
    main()
