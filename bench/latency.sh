#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Adds a network round-trip time between the benchmark program and a database container:
# a netem delay of MS milliseconds on the container's outgoing packets (the replies; the
# requests are not delayed, so a request/reply pair costs MS more). Pod-to-pod latency in a
# cloud cluster is about 0.5 to 1 ms. Both containers get the same delay (run.sh, BENCH_RTT_MS).
# Needs a Docker VM whose kernel has netem. MS 0 removes it.
#   bench/latency.sh CONTAINER MS
set -eu
if [ "$2" = 0 ]; then
  docker run --rm --cap-add NET_ADMIN --net "container:$1" alpine:3.20 sh -c 'apk add --no-cache -q iproute2 && (tc qdisc del dev eth0 root 2>/dev/null; true)'
else
  docker run --rm --cap-add NET_ADMIN --net "container:$1" alpine:3.20 sh -c "apk add --no-cache -q iproute2 && tc qdisc replace dev eth0 root netem delay ${2}ms && tc qdisc show dev eth0"
fi
