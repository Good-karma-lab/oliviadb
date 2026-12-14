#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Elle checks of transactions across records (spec/schema.md 6.2; docs/multi-raft.md for the
# distributed engine's runs) and concentrated under ONE hot root record (issue 208):
#   * cross-record (tools/elle/workload.py, elle.olv): list-append and rw-register over 1..4
#     records per transaction;
#   * hot-root (tools/elle/hotroot_workload.py, hotroot.olv): sibling branches under one hot
#     root for (a) plain + disjoint (with abort-rate/wait-time check), (b) shared secondary
#     index, (c) shared unique index, (d) cascading deletes;
#   * hot-root DL/I (oliviadb-dli-serve example elle_hotroot_dli): (e) sibling branches under
#     one hot root with DL/I read-ahead/prefetch holders active (Record and Segment locking).
#
# Each history is checked by elle-cli (fetched at its pinned release, tools/elle/fetch-elle.sh)
# for :serializable and :strict-serializable. Exit status 0 only when every history is valid.
#
#   tools/elle/run.sh              # all checks (ELLE_SUITE=all|cross|hotroot|dli)
#   tools/elle/run.sh --mutation   # the proof that the setup finds anomalies: the server built
#                                  # with tools/elle/mutation.patch (the validation of reads
#                                  # skipped for the records after the first); Elle must find
#                                  # every history invalid, else this fails
#
# Needs Java 21 or later for elle-cli ($JAVA, else $JAVA_HOME_21_X64/bin/java, else java),
# python3, curl, unzip. Not part of check.sh (which stays JVM-free); the nightly workflow runs
# both. OLIVIADB_TARGET: the cargo target directory (default target/). ELLE_TXNS, ELLE_CLIENTS,
# ELLE_KEYS, ELLE_HOTROOT_TXNS, ELLE_DLI_TXNS size the run.
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
cd "$ROOT"
mode=check
[ "${1:-}" = "--mutation" ] && mode=mutation
suite=${ELLE_SUITE:-all}
if [ "$mode" = mutation ]; then
  suite=cross
fi
PATCH=${ELLE_MUTATION_PATCH:-tools/elle/mutation.patch}
if [ "$mode" = mutation ]; then
  if [ ! -f "$PATCH" ]; then
    echo "elle: mutation patch $PATCH not found" >&2
    exit 1
  fi
  if ! git apply --check "$PATCH"; then
    echo "elle: mutation patch $PATCH failed to apply; regenerate it against current sources" >&2
    exit 1
  fi
fi
T=${OLIVIADB_TARGET:-$ROOT/target}
JAVA=${JAVA:-${JAVA_HOME_21_X64:+$JAVA_HOME_21_X64/bin/java}}
JAVA=${JAVA:-java}
JAR=$(sh tools/elle/fetch-elle.sh)
work=$(mktemp -d)
pid=
patched=0
stop_server() {
  if [ -n "$pid" ]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pid=
  fi
}
cleanup() {
  stop_server
  if [ "$patched" = 1 ]; then git apply -R "$PATCH" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT INT TERM
if [ "$mode" = mutation ]; then
  if ! git apply "$PATCH"; then
    echo "elle: mutation patch $PATCH failed to apply; regenerate it against current sources" >&2
    exit 1
  fi
  patched=1
fi

check_history() {
  label=$1
  model=$2
  h=$3
  for cm in serializable strict-serializable; do
    # elle-cli's JSON analysis: "valid?" and "anomaly-types" (its exit status is 1 when invalid).
    "$JAVA" -jar "$JAR" --model "$model" --consistency-models "$cm" \
      --anomalies G0,G1a,G1b,G1c,G-single,G2-item,lost-update,incompatible-order --output json "$h" > "$work/a.json" 2> "$work/a.err" || true
    verdict=$(python3 -c 'import json,sys
t=open(sys.argv[1]).read(); i=t.find("{")
try: a=json.loads(t[i:t.rindex("}")+1]) if i >= 0 else {}
except ValueError: a={}
v=a.get("valid?"); print({True: "true", False: "false"}.get(v, str(v) if v is not None else "none"), " ".join(a.get("anomaly-types", [])))' "$work/a.json")
    echo "elle $label $model :$cm: $verdict"
    case "$verdict" in
      "true "*|true) valid=1 ;;
      *) valid=0 ;;
    esac
    if [ "$mode" = check ] && [ $valid = 0 ]; then
      head -c 4000 "$work/a.json" >&2; cat "$work/a.err" >&2
      bad=1
    fi
    # The mutation proof: every history of the mutated server must be found invalid.
    if [ "$mode" = mutation ] && [ "${verdict%% *}" != false ]; then
      echo "elle: the mutated server's $label $model history was not found invalid for :$cm" >&2
      bad=1
    fi
  done
  if [ -n "${ELLE_KEEP:-}" ]; then mkdir -p "$ELLE_KEEP" && cp "$h" "$ELLE_KEEP/$mode-$label-$model.edn"; fi
}

start_server() {
  schema_file=$1
  tag=$2
  extra_cfg=${3:-}
  stop_server
  srv_dir="$work/$tag"
  mkdir -p "$srv_dir"
  key=$(python3 -c 'import secrets; print(secrets.token_hex(24))')
  hash=$("$T/release/oliviadb-server" --hash-key "$key")
  port=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  cp "$schema_file" "$srv_dir/schema.olv"
  cat > "$srv_dir/config.json" <<EOF2
{"listen": "127.0.0.1:$port", "dir": "$srv_dir/data", "schema": "schema.olv",
 "api_keys": [{"sha256": "$hash", "tenant": "elle", "principal": "elle", "profiles": ["read", "memory"]}]$extra_cfg}
EOF2
  "$T/release/oliviadb-server" --config "$srv_dir/config.json" > "$srv_dir/server.log" 2>&1 &
  pid=$!
  # Ready when /readyz answers; at most 60 s.
  i=0
  until curl -fsS "http://127.0.0.1:$port/readyz" >/dev/null 2>&1; do
    i=$((i + 1))
    if [ $i -gt 600 ] || ! kill -0 "$pid" 2>/dev/null; then
      cat "$srv_dir/server.log" >&2
      echo "elle: the server ($tag) did not become ready" >&2
      exit 1
    fi
    sleep 0.1
  done
}

bad=0

if [ "$suite" = all ] || [ "$suite" = cross ] || [ "$suite" = hotroot ]; then
  cargo build -q --release --locked -p oliviadb-server --target-dir "$T"
fi

if [ "$suite" = all ] || [ "$suite" = cross ]; then
  start_server tools/elle/elle.olv cross
  base=0
  for model in list-append rw-register; do
    h="$work/cross-$model.edn"
    python3 tools/elle/workload.py --url "http://127.0.0.1:$port" --key "$key" --model "$model" \
      --clients "${ELLE_CLIENTS:-16}" --txns "${ELLE_TXNS:-3000}" --keys "${ELLE_KEYS:-12}" --base "$base" --out "$h"
    base=$((base + 1000))
    check_history cross "$model" "$h"
  done
  stop_server
fi

if [ "$suite" = all ] || [ "$suite" = hotroot ]; then
  # Disable HTTP per-caller/per-address rate limits so hot-root concurrency and disjoint
  # wait-time / abort-rate measurements reflect database contention rather than 429 sleeps.
  start_server tools/elle/hotroot.olv hotroot ', "http_limits": {"requests_per_second_per_address": 0, "requests_per_second_per_caller": 0}'
  base=0
  run_id=0
  for case in plain disjoint sec-index uniq-index cascade; do
    for model in list-append rw-register; do
      h="$work/hotroot-$case-$model.edn"
      python3 tools/elle/hotroot_workload.py --url "http://127.0.0.1:$port" --key "$key" \
        --case "$case" --model "$model" --root "R$run_id" \
        --clients "${ELLE_CLIENTS:-16}" --txns "${ELLE_HOTROOT_TXNS:-1500}" --keys "${ELLE_KEYS:-12}" \
        --base "$base" --out "$h"
      base=$((base + 1000))
      run_id=$((run_id + 1))
      check_history "hotroot-$case" "$model" "$h"
    done
  done
  stop_server
fi

if [ "$suite" = all ] || [ "$suite" = hotroot ] || [ "$suite" = dli ]; then
  cargo build -q --release --locked -p oliviadb-dli-serve --example elle_hotroot_dli --target-dir "$T"
  for lvl in record segment; do
    for model in list-append rw-register; do
      h="$work/hotroot-dli-$lvl-$model.edn"
      "$T/release/examples/elle_hotroot_dli" --lock-level "$lvl" --model "$model" \
        --clients "${ELLE_DLI_CLIENTS:-8}" --readers "${ELLE_DLI_READERS:-4}" \
        --txns "${ELLE_DLI_TXNS:-600}" --keys "${ELLE_KEYS:-12}" --out "$h"
      check_history "hotroot-dli-$lvl" "$model" "$h"
    done
  done
fi

exit $bad
