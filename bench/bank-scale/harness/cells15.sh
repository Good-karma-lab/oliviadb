#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# cells14.sh OUT: the cells of docs/benchmarks.md round 14, 3 interleaved repetitions, every timed pass at least 10 s,
# RTT 0, the servers' counters of each cell in the JSON (srv_delta; BENCH_ADMIN_KEY must be the servers' operator key).
#   batch-update, 1 program, warm: defer_repl off, on (OLIVIADB_DLI_DEFER_REPL=1), PostgreSQL;
#   gu, cold, 1 and 16 programs; reads2, cold, 1 and 16 programs, both targets.
# Stops when the quiet file (QUIET_FILE) is gone. WORK: directory with jars/ and h/ (see run-net.sh).
OUT=$1; Q=${QUIET_FILE:?QUIET_FILE}; R=$(dirname "$0")/run-net.sh; export BENCH_ADMIN_KEY=${BENCH_ADMIN_KEY:?BENCH_ADMIN_KEY}
one() { [ -f "$Q" ] || { echo "quiet window ended" >&2; exit 4; }
  rep=$1; v=$2; ops=$3; shift 3
  L=$(sysctl -n vm.loadavg | awk '{print $2}'); I=$(top -l 2 -n 0 | grep 'CPU usage' | tail -1 | sed -E 's/.* ([0-9.]+)% idle.*/\1/'); t0=$(date +%s)
  JAVA_OPTS="-Dbench.sweep=${SWEEP:-1200000}" DB=bank2 RTT=0 BENCH_OPS=$ops BENCH_CUSTOMERS=1170000 timeout 1200 env WORK=$WORK $R "$@" 2>>${ERR:-/dev/null} | python3 -c 'import sys,json
for l in sys.stdin:
    if l.startswith("{"):
        d=json.loads(l); d["rep"]='$rep'; d["variant"]="'$v'"; d["load1"]='"$L"'; d["cpu_idle_pct"]='"$I"'; print(json.dumps(d))' >> "$OUT"
  echo "$(date -u +%T) rep$rep $v $* ops=$ops load1=$L $(( $(date +%s)-t0 ))s" >&2; }
for rep in ${MATRIX_REPS:-1 2 3}; do
  one $rep defer-off 20000 olivia-server warm 1 batch-update
  one $rep pg 20000 pg warm 1 batch-update
  one $rep defer-on 20000 olivia-server warm 1 batch-update OLIVIADB_DLI_DEFER_REPL=1
  for n in 1 16; do
    ops=$([ $n = 1 ] && echo 40000 || echo 300000)
    one $rep olivia $ops olivia-server cold $n gu
    one $rep pg $ops pg cold $n gu
  done
  for n in 1 16; do
    ops=$([ $n = 1 ] && echo 80000 || echo 300000)
    one $rep olivia $ops olivia-server cold $n reads2
    one $rep pg $ops pg cold $n reads2
  done
done
echo "done $(date -u +%FT%TZ)" >&2
