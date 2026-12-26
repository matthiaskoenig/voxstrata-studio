"""When the simulator writes what: "The simulator alone" of docs/results/m3-performance.md.

python3 m3-simulator-time.py <voxstrata> <study.json> <folder for the result>

Starts `voxstrata run <study> --out <folder>` and reads the root of its store every 2 ms. Prints one
line of JSON, in seconds from the start of the process: when the root was there (root_s), when each
number of written times was first seen (written_s), and the end (end_s). The folder must not exist.
"""

import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def main() -> None:
    voxstrata, study, out = sys.argv[1:]
    if Path(out).exists():
        sys.exit(f"{out} exists")
    root = Path(out) / "result.zarr" / "zarr.json"
    found: dict = {"root_s": None, "written_s": {}}
    start = time.perf_counter()

    def look() -> None:
        try:
            attributes = json.loads(root.read_text()).get("attributes", {})
        except (OSError, ValueError):
            return  # not there, or being replaced
        now = round(time.perf_counter() - start, 3)
        found["root_s"] = found["root_s"] or now
        # a mesh result has it at the top, a voxel result among the attributes of voxstrata
        within = {**attributes, **attributes.get("voxstrata", {})}
        written = next((v for k, v in within.items() if "writ" in k), None)
        found["written_s"].setdefault(str(written), now)

    # (what the simulator says goes to a file: a pipe that nobody reads until the end would hold a
    # simulator that says much)
    with tempfile.TemporaryFile() as said:
        run = subprocess.Popen(
            [voxstrata, "run", study, "--out", out],
            stdout=subprocess.DEVNULL,
            stderr=said,
        )
        while run.poll() is None:
            look()
            time.sleep(0.002)
        found["end_s"] = round(time.perf_counter() - start, 3)
        look()
        if run.returncode:
            said.seek(0)
            sys.exit(said.read().decode(errors="replace"))
    print(json.dumps(found))


main()
