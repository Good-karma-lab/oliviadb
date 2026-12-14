# SPDX-License-Identifier: Apache-2.0
"""Upgrade test (upgrade.sh): data written through one release's network API, read back and
written again through another's. Standard library only, so the same program talks to every
release.

  upgrade_check.py write    aggregates with children and a decimal, agent memory (an episode
                            and facts), a vector index's records, one approved and one
                            pending proposal
  upgrade_check.py readback  the reads of verify only: nothing is changed (a restored backup)
  upgrade_check.py verify   every item reads back as written, the pending proposal can still
                            be approved, and each kind of write works again

Expected values are the ones written here (and the routes' documented answers: docs/network-api.md,
docs/agent-memory.md, docs/vector-search.md, docs/proposals.md), never what a release printed.
Environment: OLIVIADB_URL, OLIVIADB_CA_FILE, KEYS (a directory of NAME.key files).
"""

import json
import os
import ssl
import sys
import time
import urllib.error
import urllib.request

URL, CA, KEYS = os.environ["OLIVIADB_URL"], os.environ["OLIVIADB_CA_FILE"], os.environ["KEYS"]
CTX = ssl.create_default_context(cafile=CA)
failed = 0


def check(cond, what):
    global failed
    print(("ok   " if cond else "FAIL ") + "upgrade: " + what)
    if not cond:
        failed = 1


def key(name):
    with open(os.path.join(KEYS, name + ".key")) as f:
        return f.read().strip()


def call(who, method, path, body=None, headers=None):
    h = {"Authorization": "Token " + key(who), "Content-Type": "application/json"}
    h.update(headers or {})
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(URL + path, data, h, method=method)
    try:
        with urllib.request.urlopen(req, context=CTX) as r:
            raw = r.read()
            return r.status, (json.loads(raw) if raw else {})
    except urllib.error.HTTPError as e:
        raw = e.read()
        try:
            return e.code, json.loads(raw)
        except ValueError:
            return e.code, {"raw": raw.decode(errors="replace")}


def ok(who, method, path, body=None, headers=None, what=None):
    st, j = call(who, method, path, body, headers)
    check(200 <= st < 300, f"{what or method + ' ' + path} -> {st}")
    return j


def write():
    for cid, name, region in (("C1", "Ann Lee", "EU"), ("C2", "Bob Roy", "EU")):
        ok("loader", "POST", f"/v1/aggregates/Customer/{cid}", {"fields": {"name": name, "region": region}}, what=f"insert Customer {cid}")
    ok("loader", "POST", "/v1/aggregates/Customer/C1/Account/A1", {"fields": {"currency": "EUR", "balance": "12.50"}}, what="insert Account A1")
    ok("loader", "POST", "/v1/aggregates/Customer/C1/Account/A2", {"fields": {"currency": "USD", "balance": "-0.07"}}, what="insert Account A2")
    ok("loader", "POST", "/v1/aggregates/Ledger/L1", {"fields": {"total": "100.25"}}, what="insert Ledger L1")
    # agent memory: an episode with a fact
    ok("planner", "POST", "/v1/memory/remember", {
        "step_id": "up-1", "thread": "upgrade", "text": "Dee Park works at Acme and prefers courier delivery.",
        "entities": ["Dee Park"], "facts": [{"entity": "Dee Park", "attr": "employer", "value": "Acme"}]},
       {"Idempotency-Key": "up-1"}, what="remember")
    # the vector index's records
    ok("catalog", "POST", "/v1/aggregates/Library/Guide", {"fields": {}}, what="insert Library Guide")
    ok("catalog", "POST", "/v1/aggregates/Library/Guide/Passage/1", {"fields": {
        "title": "Ice safety", "body": "Check the thickness of the ice before crossing a frozen lake.", "topic": "outdoors"}}, what="insert Passage 1")
    ok("catalog", "POST", "/v1/aggregates/Library/Guide/Passage/2", {"fields": {
        "title": "Bread", "body": "Knead the dough and let it rise for an hour.", "topic": "kitchen"}}, what="insert Passage 2")
    # proposals: one approved, one left pending
    st, p1 = call("advisor", "POST", "/v1/proposals", {"reason": "moved", "ops": [{"op": "update", "path": "Customer/C2", "fields": {"region": "US"}}]})
    check(st in (200, 201) and p1.get("status") == "pending", f"proposal 1 submitted, pending ({st})")
    st, done = call("reviewer", "POST", f"/v1/proposals/{p1['id']}/approve", {"reason": "checked"})
    check(st == 200 and done.get("status") == "approved", f"proposal 1 approved ({st})")
    st, p2 = call("advisor", "POST", "/v1/proposals", {"reason": "pending over the upgrade", "ops": [{"op": "update", "path": "Customer/C1", "fields": {"region": "UK"}}]})
    check(st in (200, 201) and p2.get("status") == "pending", f"proposal 2 submitted, left pending ({st})")
    with open(os.path.join(KEYS, "pending-proposal"), "w") as f:
        f.write(p2["id"])


def get_fields(path):
    st, j = call("loader", "GET", "/v1/aggregates/" + path)
    return st, j.get("fields", {})


def readback():
    st, f = get_fields("Customer/C1")
    check(st == 200 and f.get("name") == "Ann Lee" and f.get("region") == "EU", f"Customer C1 reads back ({st} {f})")
    st, f = get_fields("Customer/C2")
    check(st == 200 and f.get("region") == "US", f"Customer C2 holds the approved proposal's region ({f})")
    st, f = get_fields("Customer/C1/Account/A1")
    check(st == 200 and f.get("currency") == "EUR" and str(f.get("balance")) in ("12.50", "12.5"), f"Account A1 reads back, the decimal intact ({f})")
    st, f = get_fields("Customer/C1/Account/A2")
    check(st == 200 and str(f.get("balance")) in ("-0.07", "-0.070"), f"Account A2 reads back, a negative decimal intact ({f})")
    st, f = get_fields("Ledger/L1")
    check(st == 200 and str(f.get("total")) in ("100.25",), f"Ledger L1 reads back ({f})")
    # the tree read of an aggregate
    st, j = call("loader", "GET", "/v1/aggregates/Customer/C1?tree=true")
    check(st == 200 and "A1" in json.dumps(j) and "A2" in json.dumps(j), f"the tree of Customer C1 holds both accounts ({st})")
    # memory
    st, j = call("planner", "POST", "/v1/memory/search", {"query": "Dee Park Acme courier"})
    check(st == 200 and any("Acme" in json.dumps(h) for h in j.get("hits", [])), f"memory search finds the episode ({st})")
    st, j = call("planner", "POST", "/v1/memory/recall", {"query": "Where does Dee Park work", "budget": 500})
    check(st == 200 and "Acme" in json.dumps(j), f"memory recall names the employer ({st})")
    # vectors: the index is rebuilt or loaded; give it time
    hit = None
    for _ in range(60):
        st, j = call("catalog", "POST", "/v1/vector-search/passages", {"query": "Ice safety", "limit": 3})
        if st == 200 and j.get("results"):
            hit = j
            break
        time.sleep(1)
    check(hit is not None and hit["results"][0]["path"] == "Library/Guide/Passage/1" and abs(hit["results"][0]["distance"]) < 1e-6,
          "vector search finds the stored text at distance zero")
    # proposals: the pending one is still pending
    pid = open(os.path.join(KEYS, "pending-proposal")).read().strip()
    st, j = call("reviewer", "GET", "/v1/proposals")
    check(st == 200 and any(q["id"] == pid and q["status"] == "pending" for q in j.get("proposals", [])), "the pending proposal is still in the queue")
    st, f = get_fields("Customer/C1")
    check(f.get("region") == "EU", f"and its change is not in the data yet ({f})")


def verify():
    readback()
    pid = open(os.path.join(KEYS, "pending-proposal")).read().strip()
    st, done = call("reviewer", "POST", f"/v1/proposals/{pid}/approve", {"reason": "after the upgrade"})
    check(st == 200 and done.get("status") == "approved", f"the pending proposal is approved by the new release ({st})")
    st, f = get_fields("Customer/C1")
    check(f.get("region") == "UK", f"and its change is in the data ({f})")
    # writes work again: each kind
    ok("loader", "POST", "/v1/aggregates/Customer/C3", {"fields": {"name": "Cy Dunn", "region": "EU"}}, what="insert Customer C3")
    ok("loader", "POST", "/v1/aggregates/Customer/C3/Account/A1", {"fields": {"currency": "EUR", "balance": "1.00"}}, what="insert Account under C3")
    ok("loader", "PATCH", "/v1/aggregates/Customer/C3", {"fields": {"region": "US"}}, what="update Customer C3")
    ok("planner", "POST", "/v1/memory/remember", {"step_id": "up-2", "thread": "upgrade", "text": "After the upgrade: Eve Fox works at Initech.",
       "entities": ["Eve Fox"], "facts": [{"entity": "Eve Fox", "attr": "employer", "value": "Initech"}]}, {"Idempotency-Key": "up-2"}, what="remember after the upgrade")
    ok("catalog", "POST", "/v1/aggregates/Library/Guide/Passage/3", {"fields": {"title": "Tea", "body": "Steep the leaves for three minutes.", "topic": "kitchen"}}, what="insert Passage 3")
    st, p = call("advisor", "POST", "/v1/proposals", {"reason": "after", "ops": [{"op": "update", "path": "Ledger/L1", "fields": {"total": "101.00"}}]})
    check(st in (200, 201) and p.get("status") == "pending", f"a proposal is submitted ({st})")


{"write": write, "readback": readback, "verify": verify}[sys.argv[1]]()
print(("FAIL" if failed else "PASS") + " upgrade " + sys.argv[1])
sys.exit(failed)
