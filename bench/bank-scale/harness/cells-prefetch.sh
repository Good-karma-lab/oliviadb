#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# cells-prefetch.sh OUT: the cells of docs/benchmarks.md "adaptive read-ahead and the whole record", 3 interleaved
# repetitions (MATRIX_REPS), every timed pass at least 10 s (operation counts per RTT and program count, see ops()),
# the servers' counters of each cell in the JSON (srv_delta; BENCH_ADMIN_KEY must be the servers' operator key).
#   gnp-dossier (BANK2) and deep-dossier (BANK3): OliviaDB with the record prefetch on, with it off
#   (OLIVIADB_DLI_RECORD_PREFETCH=0), and PostgreSQL; gu and gn-sweep (large: bench.sweep, default 1.2 M calls):
#   OliviaDB and PostgreSQL (no record is read after a GU there). 1 and 16 programs; RTT 0, 1 and 2 ms (RTTS).
# The pattern cells (docs/benchmarks.md, "call patterns"): OFFENV=OLIVIADB_DLI_PATTERN=0 makes "off" the library without pattern
#   learning (the record prefetch stays on), and typed-dossier (GU, then GNPs of ADDRESS, CARD and ACCOUNT) is the workload they are for.
# TYPED_OPS_*: from the warm-phase rates of the pattern cells (typed-dossier, pattern on: 3.7k, 15.9k dossiers/s at RTT 0; 0.5k, 8.5k at RTT 1; the RTT 2 values are estimates, not measured). PHASE=warm for them.
# WLS: the workloads to run (default all four). Stops when the quiet file (QUIET_FILE) is gone. WORK: directory with jars/ and h/ (see run-net.sh). PHASE: cold (default) or warm.
OUT=$1; Q=${QUIET_FILE:?QUIET_FILE}; R=$(dirname "$0")/run-net.sh; export BENCH_ADMIN_KEY=${BENCH_ADMIN_KEY:?BENCH_ADMIN_KEY}
PH=${PHASE:-cold}
# Operations that take at least 10 s: the fastest cell of each row (rates seen in rounds 14 and 15, with 2x margin).
ops() { # workload n rtt (gnp-dossier: the harness runs a eighth of it)
  case "$1:$2:$3" in
    gu:1:0) echo 60000;; gu:1:1) echo 12000;; gu:1:2) echo 7000;;
    gu:16:0) echo 400000;; gu:16:1) echo 200000;; gu:16:2) echo 120000;;
    typed-dossier:1:0) echo ${TYPED_OPS_10:-800000};; typed-dossier:1:1) echo ${TYPED_OPS_11:-76000};; typed-dossier:1:2) echo ${TYPED_OPS_12:-40000};;
    typed-dossier:16:0) echo ${TYPED_OPS_160:-5200000};; typed-dossier:16:1) echo ${TYPED_OPS_161:-1200000};; typed-dossier:16:2) echo ${TYPED_OPS_162:-960000};;
    gnp-dossier:1:0) echo 199200;; gnp-dossier:1:1) echo 36800;; gnp-dossier:1:2) echo 21600;; gnp-dossier:16:0) echo 731200;; gnp-dossier:16:1) echo 532000;; gnp-dossier:16:2) echo 381600;;
    *) echo 8000;;
  esac; }
# Passes of 10.6 s on the faster of on and off, from the medians of a first pass of this matrix (those were shorter than 10 s).
deep() { case "$1:$2" in 1:0) echo 1440;; 1:1) echo 910;; 1:2) echo 680;; 16:0) echo 3350;; 16:1) echo 3570;; 16:2) echo 4080;; esac; }
OFFENV=${OFFENV:-OLIVIADB_DLI_RECORD_PREFETCH=0}
one() { [ -f "$Q" ] || { echo "quiet window ended" >&2; exit 4; }
  rep=$1; v=$2; db=$3; w=$4; n=$5; shift 5
  L=$(sysctl -n vm.loadavg | awk '{print $2}'); I=$(top -l 2 -n 0 | awk '/CPU usage/{v=$7} END{sub("%","",v); print v+0}'); t0=$(date +%s)
  ops=$(ops $w $n $RTT); [ $w = gn-sweep ] && ops=8000
  JAVA_OPTS="-Dbench.sweep=${SWEEP:-1200000}" DB=$db RTT=$RTT BENCH_OPS=$ops BENCH_DEEP_OPS=$(deep $n $RTT) \
    BENCH_CUSTOMERS=$([ $db = bank3 ] && echo 38000 || echo 1170000) timeout 1800 env WORK=$WORK $R "$@" 2>>${ERR:-/dev/null} | python3 -c 'import sys,json
for l in sys.stdin:
    if l.startswith("{"):
        d=json.loads(l); d["rep"]='$rep'; d["variant"]="'$v'"; d["rtt_ms"]='$RTT'; d["db"]="'$db'"; d["load1"]='"$L"'; d["cpu_idle_pct_before"]='"$I"'; print(json.dumps(d))' >> "$OUT"
  echo "$(date -u +%T) rep$rep $v $db $w n=$n rtt=$RTT ops=$ops load1=$L idle=$I $(( $(date +%s)-t0 ))s" >&2; }
for rep in ${MATRIX_REPS:-1 2 3}; do
  for RTT in ${RTTS:-0 1 2}; do
    for n in 1 16; do
      for w in ${WLS:-gu gn-sweep gnp-dossier deep-dossier}; do
        db=bank2; [ $w = deep-dossier ] && db=bank3
        # The first cell after a restart reads from the host's cold file cache whatever the VM drops, so the variant that
        # runs first pays for it (docs/benchmarks.md, order experiment). A discarded warm-up cell of the row comes first,
        # and the order of on and off alternates with the repetition. NO_PG=1: only the two OliviaDB variants.
        case $w in gnp-dossier|deep-dossier|typed-dossier)
          O_OUT=$OUT; OUT=/dev/null; one $rep warm $db $w $n olivia-server $PH $n $w $OFFENV; OUT=$O_OUT
          if [ $((rep % 2)) = 1 ]; then
            one $rep on $db $w $n olivia-server $PH $n $w; one $rep off $db $w $n olivia-server $PH $n $w $OFFENV
          else
            one $rep off $db $w $n olivia-server $PH $n $w $OFFENV; one $rep on $db $w $n olivia-server $PH $n $w
          fi;;
        *) one $rep on $db $w $n olivia-server $PH $n $w;;
        esac
        [ -n "${NO_PG:-}" ] || one $rep pg $db $w $n pg $PH $n $w
      done
    done
  done
done
echo "done $(date -u +%FT%TZ)" >&2
