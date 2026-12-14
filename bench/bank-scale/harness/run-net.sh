#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# run-net.sh TARGET PHASE PROGS WORKLOAD [VAR=val ...]: one cell as the harness container on the servers' network,
# JSON line(s) on stdout. RTT (ms, default 0) is added with tc netem on the harness container's eth0, for either
# target. Cold: both servers restarted and the VM's page cache dropped first (RESTART=1 forces it).
#   WORK=dir (jars/, h/); JAVA_OPTS=-Dbench.sweep=N for a large sweep.
#   BENCH_ADMIN_KEY: the server's operator key (compose: BANK_ADMIN_KEY); the cell's JSON then carries srv_delta, the change of the
#   server's own counters (`dli_server` of /v1/admin/stats) over the timed pass.
#   BENCH_IMAGE: the harness image (default oliviadb-bench:dev; its JNI library is the client, so rebuild it with the code under test).
#   DB=bank2|bank3 selects the data set; BENCH_CUSTOMERS is the number of customers (bank2) or roots (bank3).
set -u
HERE=$(cd "$(dirname "$0")" && pwd); B=${WORK:?WORK: directory with jars/ (the classpath jars and bank2.jar) and h/ (key, server.pem, store)}; t=$1; ph=$2; n=$3; w=$4; shift 4
RTT=${RTT:-0}; DB=${DB:-bank2}
cn() { [ "$t" = pg ] && echo oliviadb-bank2-pg || echo oliviadb-bank2-db; }
if [ "$ph" = cold ] || [ -n "${RESTART:-}" ]; then
  docker restart "$(cn)" >/dev/null
  until [ "$(docker inspect -f '{{.State.Health.Status}}' "$(cn)")" = healthy ]; do sleep 1; done
  docker run --rm --privileged --pid=host alpine sh -c 'sync; echo 3 > /proc/sys/vm/drop_caches'
fi
IP=$(docker inspect -f '{{(index .NetworkSettings.Networks "oliviadb-bank2_default").IPAddress}}' oliviadb-bank2-db)
docker run --rm --network oliviadb-bank2_default --cap-add NET_ADMIN -v /var/run/docker.sock:/var/run/docker.sock \
  -v $B/jars:/jars:ro -v $B/h:/h:ro -v $HERE/lib:/dlilib:ro \
  -e RTT=$RTT -e IP=$IP -e BENCH_ADMIN_KEY=${BENCH_ADMIN_KEY:-} -e BENCH_STATS_URL=https://$IP:8443/v1/admin/stats -e T=$t -e PH=$ph -e N=$n -e W=$w -e BENCH_DB=$DB -e BENCH_RTT_MS=$RTT \
  -e BENCH_CUSTOMERS=${BENCH_CUSTOMERS:-} -e BENCH_OPS=${BENCH_OPS:-4000} -e BENCH_DEEP_OPS=${BENCH_DEEP_OPS:-16} \
  -e OLIVIADB_DLI_SERVER=localhost:7655 -e OLIVIADB_DLI_KEY_FILE=/h/key -e OLIVIADB_DLI_CA_FILE=/h/server.pem \
  -e JAVA_OPTS="${JAVA_OPTS:-}" -e BENCH_STORE=/h/store -e BENCH_LIB=/dlilib -e OLIVIADB_JNI_LIB=/opt/liboliviadb_dli_jni.so \
  -e BENCH_PG_URL='jdbc:postgresql://oliviadb-bank2-pg:5432/bench?sslmode=require&user=bench&password=bench' \
  $(for kv in "$@"; do echo "-e $kv"; done) \
  ${BENCH_IMAGE:-oliviadb-bench:dev} bash -c '
    grep -v localhost /etc/hosts > /tmp/h; echo "$IP localhost" >> /tmp/h; cat /tmp/h > /etc/hosts
    [ "$RTT" = 0 ] || tc qdisc add dev eth0 root netem delay ${RTT}ms
    [ -n "$BENCH_CUSTOMERS" ] || unset BENCH_CUSTOMERS
    exec java $JAVA_OPTS -cp "/jars/*" bench.Bank2 $T $PH $N $W' 2>&1 | grep -E '^\{|Exception|Error|at bench' | head -40
