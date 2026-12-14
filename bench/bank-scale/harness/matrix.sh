#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# The bank-scale matrix: both servers (compose.yml, same memory limit), cold and warm, added
# round-trip time 0, 0.5 and 1 ms, 1 and 16 programs, the workloads of Bank2.java. Results as
# JSON lines in $OUT. The data are loaded first (docs/benchmarks.md "Bank-scale matrix"); this
# script only measures, so run it in a quiet window. Cold: the target's container is restarted
# and the Docker VM's page cache dropped before every workload, which then runs once. Warm: one
# untimed pass of the same operations, then the timed pass.
#   OUT=results/x.jsonl JNI=.../liboliviadb_dli_jni.dylib ./matrix.sh
set -euo pipefail
cd "$(dirname "$0")"
OUT=${OUT:-results/$(date +%Y%m%d-%H%M%S).jsonl}; mkdir -p "$(dirname "$OUT")"
QUIET_FILE=${QUIET_FILE:-}
[ -z "$QUIET_FILE" ] || [ -f "$QUIET_FILE" ] || { echo "no quiet window ($QUIET_FILE)"; exit 3; }
W=${WORK:-/private/tmp/p8t/h}; mkdir -p "$W"
. /private/tmp/dli-perf-8-java/tools/jdk21.sh >/dev/null
CP="${BENCH_DLI_CLASSPATH:+$BENCH_DLI_CLASSPATH:}target/bank2-0.jar:$(cat "${CPFILE:-/private/tmp/p8t/cp.txt}")"
export BENCH_OPS=${BENCH_OPS:-4000} BENCH_CUSTOMERS=${BENCH_CUSTOMERS:-116900} BENCH_CALL_GROUPS=${BENCH_CALL_GROUPS:-1}
RTTS=${RTTS:-"0 0.5 1"}; PROGS=${PROGS:-"1 16"}
WL=(${WORKLOADS:-gu gn-sweep gnp-dossier online-mix batch-update reads2 reads2-seq})
cname() { [ "$1" = pg ] && echo oliviadb-bank2-pg || echo oliviadb-bank2-db; }
env_for() { [ "$1" = olivia-server ] && echo "OLIVIADB_DLI_SERVER=localhost:57657 OLIVIADB_DLI_KEY_FILE=$W/key OLIVIADB_DLI_CA_FILE=$W/server.pem BENCH_STORE=$W/store BENCH_LIB=lib OLIVIADB_JNI_LIB=$JNI" || echo "X=1"; }
restart() { # restart the target's container, drop the VM's page cache, re-apply the delay
  docker restart "$(cname "$1")" >/dev/null
  until [ "$(docker inspect -f '{{.State.Health.Status}}' "$(cname "$1")")" = healthy ]; do sleep 1; done
  docker run --rm --privileged --pid=host alpine sh -c 'sync; echo 3 > /proc/sys/vm/drop_caches'
  [ "$2" = 0 ] || sh ../../latency.sh "$(cname "$1")" "$2" >/dev/null
}
bench() { # target phase progs [workload...]
  local t=$1; shift
  env $(env_for "$t") BENCH_RTT_MS=$RTT java -cp "$CP" bench.Bank2 "$t" "$@" 2>&1 | grep '^{' >> "$OUT"
}
for RTT in $RTTS; do
  for t in olivia-server pg; do
    for n in $PROGS; do
      for w in "${WL[@]}"; do
        [ -z "$QUIET_FILE" ] || [ -f "$QUIET_FILE" ] || { echo "quiet window ended"; exit 4; }
        [ "$w" = batch-update ] && [ "$n" != 1 ] && continue
        restart "$t" "$RTT"; bench "$t" cold "$n" "$w"
      done
      [ -n "${NOWARM:-}" ] || { restart "$t" "$RTT"; bench "$t" warm "$n"; }
    done
    sh ../../latency.sh "$(cname "$t")" 0 >/dev/null || true
  done
done
echo "done $(date -u +%FT%TZ)" >&2
