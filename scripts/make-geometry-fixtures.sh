#!/usr/bin/env bash
# The geometry/1 stores the tests read, made as voxstrata's own golden cases make them: every case
# of kind `import` named below is run from voxstrata's testdata/golden/cases.json as
# scripts/contract/golden.sh runs it (`voxstrata import <model> --out <dir> <args>`), into
# crates/voxstrata-io/tests/data/<case>.zarr.
#
# Usage: scripts/make-geometry-fixtures.sh <voxstrata binary> <voxstrata checkout>
#
# The binary is a build of the checkout (its native libraries on LD_LIBRARY_PATH). A store records
# the absolute paths of the files it was made from, so two machines make stores that differ in
# those paths and nothing else: the tests never compare a store byte for byte.
set -euo pipefail

CASES=(geometry-cube-quad geometry-slide-field)

[[ $# -eq 2 ]] || { echo "usage: $0 <voxstrata binary> <voxstrata checkout>" >&2; exit 2; }
BIN="$(realpath "$1")"
GOLDEN="$(realpath "$2")/testdata/golden"
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$HERE/crates/voxstrata-io/tests/data"
mkdir -p "$OUT"

for name in "${CASES[@]}"; do
  mapfile -d '' -t spec < <(python3 -c '
import json, sys
case = next(c for c in json.load(open(sys.argv[1])) if c["name"] == sys.argv[2])
if case.get("kind") != "import":
    sys.exit(f"{sys.argv[2]} is no case of kind import")
sys.stdout.write("\0".join([case["model"], *case["args"]]) + "\0")
' "$GOLDEN/cases.json" "$name")
  model="${spec[0]}"
  args=("${spec[@]:1}")
  dir="$OUT/$name.zarr"
  rm -rf "$dir"
  HWLOC_COMPONENTS=-gl "$BIN" import "$GOLDEN/$model" --out "$dir" "${args[@]}"
  printf '%s: %s bytes\n' "$name" "$(du -sb "$dir" | cut -f1)"
done
