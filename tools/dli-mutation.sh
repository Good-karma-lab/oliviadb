#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Mutation score of the core DL/I test crates (docs/conformance-mutation.md).
#
# Builds the DL/I crates once with `--features oliviadb-engine-dli/conformance-mutation`, verifies
# that the unmutated baseline passes, then runs each planted fault in
# tools/dli-mutation-ratchet.txt with OLIVIADB_DLI_MUTATION=<id>. Exits non-zero if the
# baseline fails or if any previously caught fault (or class) becomes missed.
#
#   sh tools/dli-mutation.sh          # run and enforce the ratchet
#   sh tools/dli-mutation.sh --bless  # rewrite tools/dli-mutation-ratchet.txt from this run
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT"

BLESS=0
if [ "${1:-}" = "--bless" ]; then
  BLESS=1
fi
RATCHET=${OLIVIADB_DLI_MUTATION_RATCHET:-"$ROOT/tools/dli-mutation-ratchet.txt"}

# The ratchet rules have their own negative tests (no build needed).
python3 -I "$ROOT/tools/mutation_ratchet_test.py" >/dev/null 2>&1 || { python3 -I "$ROOT/tools/mutation_ratchet_test.py"; exit 1; }

# Every declared fault needs a ratchet line (and the reverse) before anything is built.
python3 -I "$ROOT/tools/mutation_ratchet.py" "$ROOT/open/crates/oliviadb-dli/src/mutation.rs" "$RATCHET" \
  || { [ "$BLESS" = 1 ] || exit 1; }

# Build the C shared library first with the opt-in feature so C ABI tests load the mutated
# library, then compile all core DL/I test binaries in one invocation.
cargo build --release --locked -p oliviadb-dli-lib -p oliviadb-engine-dli --features oliviadb-engine-dli/conformance-mutation

MANIFEST_JSON=$(mktemp)
trap 'rm -f "$MANIFEST_JSON"' EXIT
cargo test --release --locked \
  -p oliviadb-engine-dli \
  -p oliviadb-dli-ffi \
  -p oliviadb-dli-jni \
  -p oliviadb-dli-lib \
  -p oliviadb-dli-serve \
  -p oliviadb-dli-view \
  --features oliviadb-engine-dli/conformance-mutation \
  --no-run --message-format=json > "$MANIFEST_JSON"

python3 - "$ROOT" "$RATCHET" "$MANIFEST_JSON" "$BLESS" <<'PY'
import json
import os
import pathlib
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(sys.argv[1]) / "tools"))
import mutation_ratchet as mr

root = pathlib.Path(sys.argv[1])
ratchet_path = pathlib.Path(sys.argv[2])
manifest_path = pathlib.Path(sys.argv[3])
bless = sys.argv[4] == "1"

pkg_order = [
    "oliviadb-dli",
    "oliviadb-dli-ffi",
    "oliviadb-dli-jni",
    "oliviadb-dli-view",
    "oliviadb-dli-serve",
    "oliviadb-dli-lib",
]
fast_targets = [
    "get_next_rules",
    "calls",
    "multiple_positioning",
    "status_coverage",
    "ancestor_walk",
    "twin_delete_work",
    "shared_calls",
]

bins = []
for line in manifest_path.read_text(encoding="utf-8").splitlines():
    if not line.startswith("{"):
        continue
    msg = json.loads(line)
    if msg.get("reason") != "compiler-artifact":
        continue
    if not msg.get("profile", {}).get("test"):
        continue
    exe = msg.get("executable")
    if not exe:
        continue
    pkg_id = msg.get("package_id", "")
    # Cargo package_id is e.g. "path+file:///.../open/crates/oliviadb-dli#oliviadb-engine-dli@0.5.1": pkg is the directory
    path_part = pkg_id.split("#", 1)[0]
    pkg = path_part.rsplit("/", 1)[-1]
    tgt = msg["target"]["name"]
    p_rank = pkg_order.index(pkg) if pkg in pkg_order else 99
    t_rank = fast_targets.index(tgt) if (pkg == "oliviadb-dli" and tgt in fast_targets) else 99
    bins.append((p_rank, t_rank, pkg, tgt, exe))

bins.sort()
if not bins:
    print("dli-mutation: no test executables found", file=sys.stderr)
    sys.exit(1)

entries = []
for raw in ratchet_path.read_text(encoding="utf-8").splitlines():
    s = raw.strip()
    if not s or s.startswith("#"):
        continue
    parts = s.split()
    if len(parts) != 3 or parts[2] not in ("caught", "missed"):
        print(f"dli-mutation: malformed ratchet line: {raw!r}", file=sys.stderr)
        sys.exit(2)
    entries.append((parts[0], parts[1], parts[2]))

def run_bin(pkg, exe, mutation_id):
    env = os.environ.copy()
    env["CARGO_MANIFEST_DIR"] = str(root / "open" / "crates" / pkg)
    if mutation_id:
        env["OLIVIADB_DLI_MUTATION"] = mutation_id
    else:
        env.pop("OLIVIADB_DLI_MUTATION", None)
    try:
        proc = subprocess.run(
            [exe, "--quiet"],
            cwd=str(root),
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=120,
        )
        return proc.returncode, proc.stdout.decode("utf-8", errors="replace")
    except subprocess.TimeoutExpired:
        return 124, "timed out after 120s"

print(f"dli-mutation: running baseline across {len(bins)} test binaries")
for _, _, pkg, tgt, exe in bins:
    rc, out = run_bin(pkg, exe, "")
    if rc != 0:
        print(f"dli-mutation: baseline FAILED in {pkg}/{tgt} (exit {rc}):", file=sys.stderr)
        print(out[-2000:], file=sys.stderr)
        sys.exit(1)
print("dli-mutation: baseline passed")

results = []
regressions = []
class_order = []
class_stats = {}

for cls, mid, want in entries:
    if cls not in class_stats:
        class_order.append(cls)
        class_stats[cls] = [0, 0]
    class_stats[cls][1] += 1
    caught_by = None
    hung = None
    for _, _, pkg, tgt, exe in bins:
        rc, out = run_bin(pkg, exe, mid)
        v = mr.verdict_for_core(rc)
        if v == "hang":
            hung = f"{pkg}/{tgt}"
            break
        if v == "caught":
            first_fail = ""
            for ln in out.splitlines():
                if ln.startswith("    ") and ln.strip() and " " not in ln.strip():
                    first_fail = ln.strip()
                    break
            caught_by = f"{pkg}/{tgt} ({first_fail})" if first_fail else f"{pkg}/{tgt}"
            break
    got = "hang" if hung else ("caught" if caught_by else "missed")
    if got == "caught":
        class_stats[cls][0] += 1
    results.append((cls, mid, got, hung or caught_by or "-"))
    print(f"  {cls:<18} {mid:<34} {got.upper():<7} {hung or caught_by or '-'}")

print("\nscore by class (core DL/I tests):")
tot_c = 0
tot_n = 0
for cls in class_order:
    c, n = class_stats[cls]
    tot_c += c
    tot_n += n
    print(f"  {cls:<18} {c}/{n}")
print(f"  {'total':<18} {tot_c}/{tot_n}")

if bless and any(g == "hang" for _, _, g, _ in results):
    print("dli-mutation: refusing to bless a run with a hang", file=sys.stderr)
    sys.exit(1)
if bless:
    lines = [
        "# SPDX-License-Identifier: Apache-2.0",
        "# Core DL/I test-suite mutation ratchet (docs/conformance-mutation.md).",
        "# Format: <class>  <mutation-id>  <caught|missed>",
        "# tools/dli-mutation.sh fails if any entry marked `caught` becomes `missed`.",
    ]
    for cls, mid, got, _ in results:
        lines.append(f"{cls:<18}{mid:<35}{got}")
    ratchet_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"dli-mutation: blessed {ratchet_path}")
elif bad := mr.failures([(c, m, g) for c, m, g, _ in results], {m: w for _, m, w in entries}):
    print("\ndli-mutation: RATCHET FAILED:", file=sys.stderr)
    for b in bad:
        print(f"  {b}", file=sys.stderr)
    sys.exit(1)
else:
    print("dli-mutation: ratchet holds")
PY
