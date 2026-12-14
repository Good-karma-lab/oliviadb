# SPDX-License-Identifier: Apache-2.0
"""Shared ratchet rules of tools/dli-mutation.sh and the enterprise replay-mutation.sh.

Verdicts: "caught" (the suite failed on its own), "missed" (the suite passed) and "hang"
(the run hit the timeout). A hang is never a catch: it fails the ratchet whatever the file
says. Every fault the code declares must have a line in the ratchet file, and every line
must name a declared fault.
"""
import pathlib
import re

HANG_RC = 124


def declared_ids(mutation_rs):
    """Fault identifiers of `Mutation::id`, one `Mutation::X => "id",` arm per fault."""
    text = pathlib.Path(mutation_rs).read_text(encoding="utf-8")
    ids = re.findall(r'^\s*Mutation::\w+\s*=>\s*"([a-z0-9-]+)",\s*$', text, re.M)
    if not ids:
        raise SystemExit(f"mutation ratchet: no fault identifiers found in {mutation_rs}")
    return ids


def completeness_errors(ids, entries):
    """Problems between the declared faults and the ratchet entries (class, id, want)."""
    listed = [e[1] for e in entries]
    errors = []
    for i in ids:
        if i not in listed:
            errors.append(f"fault {i} is declared but absent from the ratchet file")
    for i in listed:
        if i not in ids:
            errors.append(f"ratchet names {i}, which is not a declared fault")
    for i in set(listed):
        if listed.count(i) > 1:
            errors.append(f"ratchet lists {i} more than once")
    return errors


def verdict_for_core(rc):
    """A test binary run under a fault: a hang is its own verdict, never a catch."""
    if rc == HANG_RC:
        return "hang"
    return "caught" if rc != 0 else "missed"


def failures(results, wants):
    """results: [(class, id, got)], wants: {id: want}. Lines that fail the ratchet."""
    bad = []
    for cls, mid, got in results:
        if got == "hang":
            bad.append(f"{cls} {mid}: hang (timeout is not a catch)")
        elif wants.get(mid) == "caught" and got == "missed":
            bad.append(f"{cls} {mid}: caught before, missed now")
    return bad


def read_entries(path):
    out = []
    for raw in pathlib.Path(path).read_text(encoding="utf-8").splitlines():
        s = raw.strip()
        if not s or s.startswith("#"):
            continue
        parts = s.split()
        if len(parts) != 3 or parts[2] not in ("caught", "missed"):
            raise SystemExit(f"mutation ratchet: malformed ratchet line: {raw!r}")
        out.append(tuple(parts))
    return out


if __name__ == "__main__":
    import sys

    # python3 -I mutation_ratchet.py <mutation.rs> <ratchet file>: completeness check only.
    errs = completeness_errors(declared_ids(sys.argv[1]), read_entries(sys.argv[2]))
    for e in errs:
        print(f"mutation ratchet: {e}", file=sys.stderr)
    sys.exit(1 if errs else 0)
