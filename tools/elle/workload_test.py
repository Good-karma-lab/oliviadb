#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Tests of tools/elle/workload.py against a scripted server (no OliviaDB, no JVM):

* reads that meet a 503 or a dropped connection are retried with backoff, so a short
  unavailability does not turn transactions into `:fail`;
* a commit answered 429 or 503 ("not done") is sent again instead of ending `:info`;
* after an `:info` (a 504 to the commit) the client goes on as a new process, the old number
  plus the number of clients (Jepsen's crashed-process convention, cited in workload.py);
* a client that dies fails the run instead of leaving a short history.

    python3 tools/elle/workload_test.py
"""

import http.server
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))


class Store:
    """Records with versions, and a script of faults: each fault is consumed by the first
    request it matches."""

    def __init__(self, faults):
        self.lock = threading.Lock()
        self.recs = {}
        self.faults = list(faults)  # (method, path prefix, action): action 503, 504 or "drop"
        self.seen = []

    def fault(self, method, path):
        with self.lock:
            self.seen.append((method, path))
            for i, (m, p, act) in enumerate(self.faults):
                if m == method and path.startswith(p):
                    del self.faults[i]
                    return act
        return None


def handler(store):
    class H(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *a):
            pass

        def reply(self, st, v=None, headers=None):
            b = b"" if v is None else json.dumps(v).encode()
            self.send_response(st)
            for k, x in (headers or {}).items():
                self.send_header(k, x)
            self.send_header("content-length", str(len(b)))
            self.end_headers()
            self.wfile.write(b)

        def do(self, method):
            n = int(self.headers.get("content-length") or 0)
            body = json.loads(self.rfile.read(n)) if n else None
            act = store.fault(method, self.path)
            if act == "drop":
                self.close_connection = True
                return
            if act is not None:
                return self.reply(act, {"status": act}, {"retry-after": "1"} if act == 429 else {})
            with store.lock:
                if method == "GET" and self.path.startswith("/v1/aggregates/"):
                    k = self.path[len("/v1/aggregates/"):]
                    if k not in store.recs:
                        return self.reply(404)
                    fields, ver = store.recs[k]
                    return self.reply(200, {"fields": dict(fields), "version": ver})
                if method == "GET" and self.path.startswith("/v1/lookup/"):
                    ix, _, qs = self.path[len("/v1/lookup/"):].partition("?")
                    params = dict(p.split("=", 1) for p in qs.split("&") if "=" in p)
                    want = params.get("key", "")
                    field_name = "tag" if ix == "idx_by_tag" else "code"
                    res = [{"path": p} for p, (f, _) in store.recs.items() if f.get(field_name) == want]
                    return self.reply(200, {"results": res})
                if method == "POST" and self.path.startswith("/v1/aggregates/"):
                    k = self.path[len("/v1/aggregates/"):]
                    if k in store.recs:
                        return self.reply(409)
                    store.recs[k] = (dict(body["fields"]), 1)
                    return self.reply(201, {})
                if method == "POST" and self.path == "/v1/txn":
                    ops = body["ops"]
                    for o in ops:
                        if o["op"] == "unchanged":
                            if o["path"] not in store.recs or store.recs[o["path"]][1] != o["since"]:
                                return self.reply(412)
                        elif o["op"] == "insert" and o["path"] in store.recs:
                            return self.reply(409)
                    # Enforce unique code across UniqBranch nodes if present.
                    owners = {f["code"]: p for p, (f, _) in store.recs.items() if "/UniqBranch/" in p and "code" in f}
                    for o in ops:
                        if o["op"] == "update" and "/UniqBranch/" in o["path"] and "code" in o["fields"]:
                            old_code = store.recs[o["path"]][0].get("code")
                            if old_code in owners and owners[old_code] == o["path"]:
                                del owners[old_code]
                            nc = o["fields"]["code"]
                            if nc in owners and owners[nc] != o["path"]:
                                return self.reply(409, {"type": "conflict", "detail": "unique"})
                            owners[nc] = o["path"]
                    for o in ops:
                        if o["op"] == "update":
                            cur, ver = store.recs[o["path"]]
                            nxt = dict(cur)
                            nxt.update(o["fields"])
                            store.recs[o["path"]] = (nxt, ver + 1)
                        elif o["op"] == "insert":
                            store.recs[o["path"]] = (dict(o["fields"]), 1)
                        elif o["op"] == "delete":
                            p = o["path"]
                            if p in store.recs:
                                del store.recs[p]
                            for k in [k for k in store.recs if k.startswith(p + "/")]:
                                del store.recs[k]
                            if "/Target/" in p:
                                root, tid = p.split("/Target/", 1)
                                dep_prefix = f"{root}/Dep/"
                                doomed = [k for k, (f, _) in store.recs.items() if k.startswith(dep_prefix) and f.get("target") == tid]
                                for dk in doomed:
                                    del store.recs[dk]
                                    for sk in [k for k in store.recs if k.startswith(dk + "/")]:
                                        del store.recs[sk]
                    return self.reply(200, {"attempts": 1})
            self.reply(400)

        def do_GET(self):
            self.do("GET")

        def do_POST(self):
            self.do("POST")

    return H


def run(faults, clients=1, txns=6, extra=(), keys=4):
    store = Store(faults)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler(store))
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        with tempfile.TemporaryDirectory() as d:
            out = os.path.join(d, "h.edn")
            p = subprocess.run(
                [sys.executable, os.path.join(HERE, "workload.py"), "--url", f"http://127.0.0.1:{srv.server_address[1]}", "--key", "k",
                 "--model", "list-append", "--clients", str(clients), "--txns", str(txns), "--keys", str(keys), "--out", out, *extra],
                capture_output=True, timeout=120)
            if p.returncode != 0:
                raise subprocess.CalledProcessError(p.returncode, "workload.py", p.stdout, p.stderr.decode()[-2000:])
            with open(out) as f:
                lines = f.read().splitlines()
    finally:
        srv.shutdown()
        srv.server_close()
    return store, lines


def field(line, name):
    i = line.index(name + " ") + len(name) + 1
    j = i
    while line[j] not in ",}":
        j += 1
    return line[i:j]


def completions(lines):
    return [(field(l, ":type"), int(field(l, ":process"))) for l in lines if ":type :invoke" not in l]


class Workload(unittest.TestCase):
    def test_reads_wait_out_unavailability(self):
        # The first reads meet 503s and a dropped connection; every transaction still ends
        # :ok (one client: no conflicts), and the faults were all served.
        faults = [("GET", "/v1/aggregates/", 503), ("GET", "/v1/aggregates/", "drop"), ("GET", "/v1/aggregates/", 503)]
        store, lines = run(faults)
        self.assertEqual(store.faults, [])
        self.assertEqual([t for t, _ in completions(lines)], [":ok"] * 6)

    def test_commit_not_done_is_sent_again(self):
        # 429 and 503 mean "not done" (docs/network-api.md, "Errors"): the commit is sent
        # again (after Retry-After for the 429) and the transaction ends :ok, not :info.
        faults = [("POST", "/v1/txn", 503), ("POST", "/v1/txn", 429), ("GET", "/v1/aggregates/", 429)]
        store, lines = run(faults, txns=3)
        self.assertEqual(store.faults, [])
        self.assertEqual(completions(lines), [(":ok", 0)] * 3)
        self.assertEqual(sum(1 for m, p in store.seen if (m, p) == ("POST", "/v1/txn")), 5)

    def test_reads_fail_after_retry_for(self):
        # Unavailable for longer than --retry-for: the transaction is :fail (nothing sent).
        faults = [("GET", "/v1/aggregates/", 503)] * 400
        _, lines = run(faults, txns=1, extra=("--retry-for", "0.3"))
        self.assertEqual(completions(lines), [(":fail", 0)])

    def test_new_process_after_info(self):
        # The second commit is answered 504 (outcome unknown): :info, and the client's
        # later transactions belong to process 0 + 2 clients = 2; the other client keeps 1
        # unless it meets the fault itself.
        _, lines = run([("POST", "/v1/txn", 504)], clients=2, txns=8)
        c = completions(lines)
        infos = [p for t, p in c if t == ":info"]
        self.assertEqual(len(infos), 1, c)
        crashed = infos[0]
        after = c[[t for t, _ in c].index(":info") + 1:]
        procs = {p for _, p in after}
        self.assertNotIn(crashed, procs, c)
        # The fault meets the first commit, so the crashed client has transactions after it.
        self.assertIn(crashed + 2, procs, c)
        # Every process has at most one operation open at a time.
        open_ = set()
        for l in lines:
            p = int(field(l, ":process"))
            if ":type :invoke" in l:
                self.assertNotIn(p, open_, l)
                open_.add(p)
            elif field(l, ":type") != ":info":
                open_.discard(p)

    def test_a_dead_client_fails_the_run(self):
        # Two records cannot give a transaction over up to four: the client dies, and the
        # run must fail rather than write the short history.
        with self.assertRaises(subprocess.CalledProcessError):
            run([], keys=2)

    def test_mutation_patch_applies_cleanly(self):
        root = os.path.abspath(os.path.join(HERE, "..", ".."))
        p = subprocess.run(["git", "apply", "--check", "tools/elle/mutation.patch"], cwd=root, capture_output=True, text=True)
        self.assertEqual(p.returncode, 0, f"tools/elle/mutation.patch does not apply:\n{p.stderr}")

    def test_broken_mutation_patch_fails_with_clear_message(self):
        root = os.path.abspath(os.path.join(HERE, "..", ".."))
        with tempfile.NamedTemporaryFile("w", suffix=".patch", delete=False) as f:
            f.write("--- a/open/crates/oliviadb-server/src/native/write.rs\n"
                    "+++ b/open/crates/oliviadb-server/src/native/write.rs\n"
                    "@@ -1,3 +1,4 @@\n"
                    " nonexistent context line\n"
                    "+broken mutation\n")
            bad_patch = f.name
        try:
            env = dict(os.environ, ELLE_MUTATION_PATCH=bad_patch)
            p = subprocess.run(["sh", "tools/elle/run.sh", "--mutation"], cwd=root, env=env, capture_output=True, text=True)
            self.assertNotEqual(p.returncode, 0)
            self.assertIn("failed to apply", p.stderr)
        finally:
            os.unlink(bad_patch)


def run_hotroot(case, faults=(), clients=2, txns=8, extra=(), keys=6, model="list-append"):
    store = Store(faults)
    srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler(store))
    t = threading.Thread(target=srv.serve_forever, daemon=True)
    t.start()
    try:
        with tempfile.TemporaryDirectory() as d:
            out = os.path.join(d, "h.edn")
            p = subprocess.run(
                [sys.executable, os.path.join(HERE, "hotroot_workload.py"), "--url", f"http://127.0.0.1:{srv.server_address[1]}", "--key", "k",
                 "--case", case, "--model", model, "--clients", str(clients), "--txns", str(txns), "--keys", str(keys), "--out", out, *extra],
                capture_output=True, timeout=120)
            if p.returncode != 0:
                raise subprocess.CalledProcessError(p.returncode, "hotroot_workload.py", p.stdout, p.stderr.decode()[-2000:])
            with open(out) as f:
                lines = f.read().splitlines()
    finally:
        srv.shutdown()
        srv.server_close()
    return store, lines


class HotRootWorkload(unittest.TestCase):
    def test_all_hotroot_cases_run_and_emit_valid_history(self):
        for case in ("plain", "disjoint", "sec-index", "uniq-index", "cascade"):
            _, lines = run_hotroot(case, clients=2, txns=8, keys=6)
            self.assertEqual(len(lines), 16, f"case {case}: expected 8 invoke + 8 completion lines")

    def test_disjoint_fails_when_abort_rate_exceeds_limit(self):
        # Injecting a 412 conflict on a disjoint client commit must fail the abort-rate check.
        with self.assertRaises(subprocess.CalledProcessError) as ctx:
            run_hotroot("disjoint", faults=[("POST", "/v1/txn", 412)], clients=2, txns=4, extra=("--max-abort-rate", "0.0"))
        self.assertIn("abort rate", ctx.exception.stderr)


if __name__ == "__main__":
    unittest.main()
