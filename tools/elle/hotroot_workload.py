#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Hot-root Elle workloads (issue 208): concurrent transactions concentrated under ONE hot
root record (`HotRoot/R0` of tools/elle/hotroot.olv), touching different child branches
within `txn scope aggregate` (spec/schema.md 6.2).

Cases (`--case`):
  plain      (a) sibling child branches (`BranchA`, `BranchB`) with no shared index;
  disjoint   (a) independent branches per client under the same hot root — measures abort
                 rate (must stay <= --max-abort-rate, default 0.005) and wait time;
  sec-index  (b) child branches (`IdxBranch`) sharing a synchronous non-unique secondary
                 index (`idx_by_tag`), rotating tags across a hot 2-tag pool;
  uniq-index (c) child branches (`UniqBranch`) sharing a synchronous unique secondary index
                 (`uniq_by_code`), contending on a shared code pool across branches;
  cascade    (d) sibling branches with `on delete cascade` (`Target` <- `Dep` -> `Leaf`)
                 mixed into the same transactions as the Elle registers, plus an orphan
                 check after the run.

Every case writes an Elle EDN history (`list-append` or `rw-register`) for `elle-cli`
(`:serializable` and `:strict-serializable`).
"""

import argparse
import os
import random
import re
import sys
import threading
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from workload import Client, edn, problem  # noqa: E402


def key_path(case, root, k):
    if case in ("plain", "disjoint", "cascade"):
        branch = "BranchA" if k % 2 == 0 else "BranchB"
        return f"HotRoot/{root}/{branch}/k{k}"
    if case == "sec-index":
        return f"HotRoot/{root}/IdxBranch/k{k}"
    if case == "uniq-index":
        return f"HotRoot/{root}/UniqBranch/k{k}"
    raise ValueError(case)


def init_fields(case, root, k):
    if case == "sec-index":
        return {"tag": f"hot-{k % 2}", "val": ""}
    if case == "uniq-index":
        return {"code": f"{root}-init-{k}", "val": ""}
    return {"val": ""}


def setup_hotroot(c, case, root, base, nkeys, cascade_slots):
    r = c.retrying("POST", f"/v1/aggregates/HotRoot/{root}", {"fields": {"label": "hot-root"}})
    st, v = r if r is not None else (None, f"unavailable for {c.retry_for} s")
    if st not in (201, 409):
        sys.exit(f"hotroot: creating HotRoot/{root}: {st} {v}")
    for i in range(nkeys):
        k = base + i
        p = key_path(case, root, k)
        r = c.retrying("POST", f"/v1/aggregates/{p}", {"fields": init_fields(case, root, k)})
        st, v = r if r is not None else (None, f"unavailable for {c.retry_for} s")
        if st not in (201, 409):
            sys.exit(f"hotroot: creating {p}: {st} {v}")
    if case == "cascade":
        for s in range(cascade_slots):
            tp = f"HotRoot/{root}/Target/t{s}"
            dp = f"HotRoot/{root}/Dep/d{s}"
            lp = f"{dp}/Leaf/s0"
            for p, fields in [
                (tp, {"val": "init"}),
                (dp, {"target": f"t{s}", "val": "init"}),
                (lp, {"val": "init"}),
            ]:
                r = c.retrying("POST", f"/v1/aggregates/{p}", {"fields": fields})
                st, v = r if r is not None else (None, f"unavailable for {c.retry_for} s")
                if st not in (201, 409):
                    sys.exit(f"hotroot: creating {p}: {st} {v}")


def run_txn(c, case, root, model, ops, rng, contend, cascade_slots, next_cascade_id):
    """Returns (type, completed micro-operations, error, attempts)."""
    keys = sorted({k for _, k, _ in ops})
    seen = {}
    for k in keys:
        p = key_path(case, root, k)
        r = c.retrying("GET", f"/v1/aggregates/{p}")
        if r is None:
            return ":fail", ops, f"GET {p}: unavailable for {c.retry_for} s", 0
        st, node = r
        if st != 200:
            return ":fail", ops, f"GET {p}: {problem(st, node)}", 0
        seen[k] = (node["fields"].get("val", ""), node["version"], node["fields"])

    body = [{"op": "unchanged", "path": key_path(case, root, k), "since": seen[k][1]} for k in keys]
    now = {k: seen[k][0] for k in keys}
    done = []
    written = set()
    for f, k, v in ops:
        if f == ":r":
            cur = now[k]
            if model == "list-append":
                done.append([f, k, [int(x) for x in cur.split()]])
            else:
                done.append([f, k, int(cur) if cur else None])
        elif f == ":append":
            now[k] = f"{now[k]} {v}".strip()
            done.append([f, k, v])
            written.add(k)
        else:
            now[k] = str(v)
            done.append([f, k, v])
            written.add(k)

    for k in keys:
        if k not in written:
            continue
        fields = {"val": now[k]}
        if case == "sec-index":
            fields["tag"] = f"hot-{rng.randint(0, 1)}"
        elif case == "uniq-index":
            if rng.random() < contend:
                fields["code"] = f"{root}-shared-{rng.randint(0, 3)}"
            else:
                fields["code"] = f"{root}-u-{k}-{next_cascade_id()}"
        body.append({"op": "update", "path": key_path(case, root, k), "fields": fields})

    if case == "cascade" and cascade_slots > 0:
        slot = rng.randrange(cascade_slots)
        tp = f"HotRoot/{root}/Target/t{slot}"
        dp = f"HotRoot/{root}/Dep/d{slot}"
        lp = f"{dp}/Leaf/s0"
        r = c.retrying("GET", f"/v1/aggregates/{dp}")
        if r is None:
            return ":fail", ops, f"GET {dp}: unavailable for {c.retry_for} s", 0
        st, node = r
        if st == 200:
            choice = rng.random()
            if choice < 0.35:
                # Derived work: deleting Target/t{slot} cascades to Dep/d{slot} and Leaf/s0.
                body.append({"op": "delete", "path": tp, "if_exists": True})
            elif choice < 0.70:
                # Guarded update of the cascaded sibling branch Dep/d{slot}: conflicts with
                # a concurrent cascade delete of Target/t{slot}.
                body.append({"op": "unchanged", "path": dp, "since": node["version"]})
                body.append({"op": "update", "path": dp, "fields": {"val": f"v{next_cascade_id()}"}})
            else:
                # Subtree delete of Dep/d{slot} (cascades to Leaf/s0).
                body.append({"op": "delete", "path": dp, "if_exists": True})
        elif st == 404:
            # Re-populate Target + Dep + Leaf if deleted.
            rt = c.retrying("GET", f"/v1/aggregates/{tp}")
            if rt is None:
                return ":fail", ops, f"GET {tp}: unavailable for {c.retry_for} s", 0
            if rt[0] == 404:
                body.append({"op": "insert", "path": tp, "fields": {"val": f"t{next_cascade_id()}"}})
            body.append({"op": "insert", "path": dp, "fields": {"target": f"t{slot}", "val": f"d{next_cascade_id()}"}})
            body.append({"op": "insert", "path": lp, "fields": {"val": f"l{next_cascade_id()}"}})
        else:
            return ":fail", ops, f"GET {dp}: {problem(st, node)}", 0

    r = c.retrying("POST", "/v1/txn", {"ops": body}, idempotent=False)
    if r is None:
        return ":fail", ops, f"commit: unavailable for {c.retry_for} s", 0
    st, v = r
    if st == 200:
        attempts = v.get("attempts", 1) if isinstance(v, dict) else 1
        return ":ok", done, None, attempts
    if 400 <= st < 500:
        return ":fail", ops, f"commit: {problem(st, v)}", 0
    return ":info", ops, f"commit: {problem(st, v)}", 0


def verify_postconditions(c, case, root, base, nkeys, cascade_slots):
    if case == "sec-index":
        expected = {"hot-0": set(), "hot-1": set()}
        for i in range(nkeys):
            p = key_path(case, root, base + i)
            r = c.retrying("GET", f"/v1/aggregates/{p}")
            if r is None or r[0] != 200:
                sys.exit(f"hotroot: post-check GET {p} failed: {r}")
            tag = r[1]["fields"]["tag"]
            expected.setdefault(tag, set()).add(p)
        for tag, want in expected.items():
            r = c.retrying("GET", f"/v1/lookup/idx_by_tag?key={tag}&limit=1000")
            if r is None or r[0] != 200:
                sys.exit(f"hotroot: post-check lookup idx_by_tag={tag} failed: {r}")
            got = {item["path"] for item in r[1].get("results", []) if item["path"].startswith(f"HotRoot/{root}/")}
            if got != want:
                sys.exit(f"hotroot: secondary index mismatch for tag={tag}: lookup={sorted(got)} nodes={sorted(want)}")
    elif case == "uniq-index":
        codes = {}
        for i in range(nkeys):
            p = key_path(case, root, base + i)
            r = c.retrying("GET", f"/v1/aggregates/{p}")
            if r is None or r[0] != 200:
                sys.exit(f"hotroot: post-check GET {p} failed: {r}")
            code = r[1]["fields"]["code"]
            if code in codes:
                sys.exit(f"hotroot: unique index violated: {p} and {codes[code]} share code={code}")
            codes[code] = p
        for code, owner in codes.items():
            r = c.retrying("GET", f"/v1/lookup/uniq_by_code?key={code}&limit=10")
            if r is None or r[0] != 200:
                sys.exit(f"hotroot: post-check lookup uniq_by_code={code} failed: {r}")
            got = [item["path"] for item in r[1].get("results", [])]
            if got != [owner]:
                sys.exit(f"hotroot: unique index mismatch for code={code}: lookup={got} want={[owner]}")
    elif case == "cascade":
        for s in range(cascade_slots):
            tp = f"HotRoot/{root}/Target/t{s}"
            dp = f"HotRoot/{root}/Dep/d{s}"
            lp = f"{dp}/Leaf/s0"
            rt = c.retrying("GET", f"/v1/aggregates/{tp}")
            rd = c.retrying("GET", f"/v1/aggregates/{dp}")
            rl = c.retrying("GET", f"/v1/aggregates/{lp}")
            if rt is None or rd is None or rl is None:
                sys.exit(f"hotroot: post-check cascade slot {s} unavailable")
            if rt[0] == 404 and rd[0] == 200:
                sys.exit(f"hotroot: cascade anomaly: {tp} is deleted (404) but orphan {dp} still exists!")
            if rd[0] == 404 and rl[0] == 200:
                sys.exit(f"hotroot: subtree cascade anomaly: {dp} is deleted (404) but orphan {lp} still exists!")


def percentile(xs, p):
    if not xs:
        return 0.0
    s = sorted(xs)
    idx = min(len(s) - 1, max(0, int(round((len(s) - 1) * p))))
    return s[idx]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", required=True)
    ap.add_argument("--key", required=True)
    ap.add_argument("--case", choices=["plain", "disjoint", "sec-index", "uniq-index", "cascade"], required=True)
    ap.add_argument("--model", choices=["list-append", "rw-register"], required=True)
    ap.add_argument("--root", default="R0", help="id of the single hot root record")
    ap.add_argument("--clients", type=int, default=16)
    ap.add_argument("--txns", type=int, default=2000, help="transactions in all")
    ap.add_argument("--keys", type=int, default=12, help="child keys under the hot root (ignored for disjoint: 2 per client)")
    ap.add_argument("--seed", type=int, default=1)
    ap.add_argument("--timeout", type=float, default=10.0)
    ap.add_argument("--retry-for", type=float, default=30.0)
    ap.add_argument("--base", type=int, default=0)
    ap.add_argument("--contend", type=float, default=0.30, help="uniq-index: probability of claiming a shared unique code")
    ap.add_argument("--cascade-slots", type=int, default=4, help="cascade: Target/Dep/Leaf slots under the hot root")
    ap.add_argument("--max-abort-rate", type=float, default=0.005, help="disjoint: maximum allowed abort rate (default 0.5%%)")
    ap.add_argument("--skip-postcheck", action="store_true", help="skip post-run lookup/orphan verification (for minimal mock servers)")
    ap.add_argument("--out", required=True)
    a = ap.parse_args()

    nkeys = a.clients * 2 if a.case == "disjoint" else a.keys
    base = a.base
    setup = Client(a.url, a.key, a.timeout, a.retry_for)
    setup_hotroot(setup, a.case, a.root, base, nkeys, a.cascade_slots if a.case == "cascade" else 0)

    lock = threading.Lock()
    history = []
    counter = [0]
    cascade_seq = [0]
    latencies_ms = []
    attempts_list = []
    t0 = time.monotonic_ns()

    def log(op):
        with lock:
            op[":index"] = len(history)
            op[":time"] = time.monotonic_ns() - t0
            history.append(op)

    def next_value():
        with lock:
            counter[0] += 1
            return counter[0]

    def next_cascade_id():
        with lock:
            cascade_seq[0] += 1
            return cascade_seq[0]

    per = a.txns // a.clients

    def worker(p):
        rng = random.Random(a.seed * 1000 + p)
        c = Client(a.url, a.key, a.timeout, a.retry_for, random.Random(a.seed * 1000 + p + 500))
        process = p
        for _ in range(per):
            if a.case == "disjoint":
                # Client p owns exclusively BranchA/k{base + 2*p} and BranchB/k{base + 2*p + 1}.
                recs = [2 * p, 2 * p + 1]
                rng.shuffle(recs)
            else:
                recs = rng.sample(range(nkeys), rng.randint(1, min(4, nkeys)))
            ops = []
            for k in recs:
                for _ in range(rng.randint(1, 2)):
                    if rng.random() < 0.5:
                        ops.append([":r", base + k, None])
                    elif a.model == "list-append":
                        ops.append([":append", base + k, next_value()])
                    else:
                        ops.append([":w", base + k, next_value()])
            rng.shuffle(ops)
            log({":type": ":invoke", ":f": ":txn", ":value": [list(o) for o in ops], ":process": process})
            ts_start = time.monotonic_ns()
            try:
                typ, val, err, att = run_txn(
                    c, a.case, a.root, a.model, ops, rng, a.contend, a.cascade_slots, next_cascade_id
                )
            except Exception as e:
                typ, val, err, att = ":info", ops, f"{type(e).__name__}: {e}"[:200], 0
            dur_ms = (time.monotonic_ns() - ts_start) / 1e6
            with lock:
                latencies_ms.append(dur_ms)
                if att:
                    attempts_list.append(att)
            op = {":type": typ, ":f": ":txn", ":value": val, ":process": process}
            if err:
                op[":error"] = err
            log(op)
            if typ == ":info":
                process += a.clients
                c.backoff()

    errors = []

    def guarded(p):
        try:
            worker(p)
        except BaseException as e:
            with lock:
                errors.append(f"client {p}: {e!r}")
            raise

    ts = [threading.Thread(target=guarded, args=(p,)) for p in range(a.clients)]
    for t in ts:
        t.start()
    for t in ts:
        t.join()
    if errors:
        sys.exit("hotroot: " + "; ".join(errors))

    if not a.skip_postcheck:
        verify_postconditions(setup, a.case, a.root, base, nkeys, a.cascade_slots if a.case == "cascade" else 0)

    with open(a.out, "w") as f:
        for op in history:
            f.write(edn(op) + "\n")

    count = {}
    for op in history:
        if op[":type"] != ":invoke":
            count[op[":type"]] = count.get(op[":type"], 0) + 1
    total = len(history) // 2
    fails = count.get(":fail", 0)
    infos = count.get(":info", 0)
    abort_rate = (fails + infos) / total if total else 0.0
    p50 = percentile(latencies_ms, 0.50)
    p95 = percentile(latencies_ms, 0.95)
    p99 = percentile(latencies_ms, 0.99)
    mean_att = (sum(attempts_list) / len(attempts_list)) if attempts_list else 0.0
    max_att = max(attempts_list) if attempts_list else 0
    print(
        f"hotroot {a.case} {a.model}: {total} txns, "
        + ", ".join(f"{k[1:]} {n}" for k, n in sorted(count.items()))
        + f" | abort_rate={abort_rate:.4f} lat_ms(p50={p50:.2f} p95={p95:.2f} p99={p99:.2f}) attempts(mean={mean_att:.2f} max={max_att})"
    )
    why = {}
    for op in history:
        if ":error" in op:
            r = re.sub(r"\d+", "N", op[":error"])
            why[r] = why.get(r, 0) + 1
    for r, n in sorted(why.items(), key=lambda x: -x[1])[:6]:
        print(f"  {n:6} {r}")

    if a.case == "disjoint" and abort_rate > a.max_abort_rate:
        sys.exit(f"hotroot disjoint: abort rate {abort_rate:.4f} exceeded max {a.max_abort_rate:.4f} ({fails} fail, {infos} info of {total})")


if __name__ == "__main__":
    main()
