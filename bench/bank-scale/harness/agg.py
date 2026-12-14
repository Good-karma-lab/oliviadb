# SPDX-License-Identifier: Apache-2.0
# agg.py FILE.jsonl: medians per (workload, programs, rtt) and the OliviaDB / PostgreSQL ratio.
import json,sys,statistics as st,collections
rows=[json.loads(l) for l in open(sys.argv[1])]
g=collections.defaultdict(list)
for r in rows: g[(r["workload"],r["programs"],float(r["rtt_ms"]),r["target"])].append(r)
def med(rs,k):
    v=[r[k] for r in rs if r.get(k) is not None]
    return st.median(v) if v else None
def per_call(rs,k):  # per call from per-op
    v=[r[k]*r["ops"]/r["calls"] for r in rs if r.get(k) is not None]
    return st.median(v) if v else None
out=[]
for w in ["gu","gnp-dossier","gn-sweep","deep-dossier","ge"]:
  for p in (1,16):
    for rtt in (0,0.5,1):
      o=g.get((w,p,rtt,"olivia-server")); q=g.get((w,p,rtt,"pg"))
      if not o or not q: continue
      cps=lambda rs: st.median([r["calls"]/r["secs"] for r in rs])
      crc=len({r["crc"] for r in o+q})==1 if True else None
      co=cps(o); cq=cps(q)
      print("%-13s p%-2d rtt%-3s calls/s olv %9.0f pg %9.0f ratio %5.2f | p50us %7.0f %7.0f | srvcpu/call %6.1f %6.1f | cli %6.1f %6.1f | rbytes/call %7.0f %7.0f | n=%d,%d crc_eq=%s"%(w,p,rtt,co,cq,co/cq,med(o,"p50_us"),med(q,"p50_us"),per_call(o,"server_cpu_us_per_op"),per_call(q,"server_cpu_us_per_op"),per_call(o,"client_cpu_us_per_op"),per_call(q,"client_cpu_us_per_op"),per_call(o,"read_bytes_per_op"),per_call(q,"read_bytes_per_op"),len(o),len(q),crc))
