#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# cells-net.sh OUT: the whole matrix, 3 interleaved repetitions; stops when the quiet file is gone.
#   cold cells: gu, gnp-dossier, gn-sweep (BANK2, 1.17 M customers) and deep-dossier (BANK3, 38,000 roots),
#   1 and 16 programs, RTT 0, 0.5 and 1 ms, both targets; then warm "ge" (a GU that finds nothing) at 1 program.
# MATRIX_REPS (default "1 2 3"), RTTS, ONLY (a workload) narrow it for a trial.
OUT=$1; Q=${QUIET_FILE:?QUIET_FILE}; R=$(dirname "$0")/run-net.sh
one() { [ -f "$Q" ] || { echo "quiet window ended" >&2; exit 4; }
  rep=$1; db=$2; ph=$3; shift 3
  L=$(sysctl -n vm.loadavg | awk '{print $2}')
  t0=$(date +%s)
  DB=$db RTT=$RTT BENCH_CUSTOMERS=$([ $db = bank3 ] && echo 38000 || echo 1170000) timeout 900 env WORK=$WORK $R "$@" 2>>${ERR:-/dev/null} | python3 -c 'import sys,json
for l in sys.stdin:
    if l.startswith("{"):
        d=json.loads(l); d["rep"]='$rep'; d["db"]="'$db'"; d["load1"]='"$L"'; print(json.dumps(d))' >> "$OUT"
  echo "$(date -u +%T) rep$rep $db $* rtt=$RTT load1=$L $(( $(date +%s)-t0 ))s" >&2; }
for rep in ${MATRIX_REPS:-1 2 3}; do
  for RTT in ${RTTS:-0 0.5 1}; do
    for n in 1 16; do
      for w in ${WORKLOADS:-gu gnp-dossier gn-sweep deep-dossier}; do
        [ -z "${ONLY:-}" ] || [ "$w" = "$ONLY" ] || continue
        db=bank2; [ $w = deep-dossier ] && db=bank3
        one $rep $db cold olivia-server cold $n $w
        one $rep $db cold pg cold $n $w
      done
    done
    if [ -z "${ONLY:-}" ]; then
      one $rep bank2 warm olivia-server warm 1 ge
      one $rep bank2 warm pg warm 1 ge
    fi
  done
done
echo "done $(date -u +%FT%TZ)" >&2
