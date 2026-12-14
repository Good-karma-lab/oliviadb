#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Markdown tables of a matrix run: table.py results.jsonl  (one table per phase and RTT)."""
import json, sys
rows = [json.loads(l) for l in open(sys.argv[1])]
key = lambda r: (r["phase"], r["rtt_ms"], r["programs"], r["workload"])
by = {}
for r in rows: by.setdefault(key(r), {})[r["target"]] = r
def f(x, n=0): return "-" if x is None else f"{x:,.{n}f}"
for ph in ("cold", "warm"):
    for rtt in sorted({r["rtt_ms"] for r in rows}, key=float):
        sel = sorted(k for k in by if k[0] == ph and k[1] == rtt)
        if not sel: continue
        print(f"\n{ph}, added round trip {rtt} ms\n")
        print("| programs | workload | OliviaDB ops/s | PG ops/s | OliviaDB p50 / p99 us | PG p50 / p99 us | OliviaDB srv CPU us/op | PG srv CPU us/op | OliviaDB read B/op | PG read B/op | load (before) |")
        print("|---|---|---|---|---|---|---|---|---|---|---|")
        for k in sorted(sel, key=lambda k: (k[2], k[3])):
            o, p = by[k].get("olivia-server"), by[k].get("pg")
            g = lambda r, a, n=0: f(r[a], n) if r else "-"
            print(f"| {k[2]} | {k[3]} | {g(o,'ops_per_s')} | {g(p,'ops_per_s')} | {g(o,'p50_us')} / {g(o,'p99_us')} | {g(p,'p50_us')} / {g(p,'p99_us')} | {g(o,'server_cpu_us_per_op')} | {g(p,'server_cpu_us_per_op')} | {g(o,'read_bytes_per_op')} | {g(p,'read_bytes_per_op')} | {(o or p)['load_before'].split()[0]} |")
