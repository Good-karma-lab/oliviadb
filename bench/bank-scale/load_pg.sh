#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Loads customers [FROM, TO) into the PostgreSQL of compose.yml with COPY, streamed through
# FIFOs (nothing is written to disk but the database), then adds the foreign keys and
# analyzes. Prints one JSON line with the times.
#   load_pg.sh FROM TO
set -euo pipefail
cd "$(dirname "$0")"
PGC=${PGC:-oliviadb-bank-pg}   # the container of compose.yml; no psql is needed on the host
psql() { docker exec -i "$PGC" psql -U bench bench "$@"; }
F=$1 T=$2
D=$(mktemp -d); trap 'rm -rf "$D"' EXIT
psql -q -v ON_ERROR_STOP=1 < schema.sql
tabs="customer address card account stmt txn txnleg"
for t in $tabs; do mkfifo "$D/$t.csv"; done
t0=$(date +%s)
pids=()
for t in $tabs; do
  psql -q -v ON_ERROR_STOP=1 -c "COPY $t FROM STDIN (FORMAT csv)" < "$D/$t.csv" & pids+=($!)
done
python3 gen.py csvall "$D" "$F" "$T"
for p in "${pids[@]}"; do wait "$p"; done
t1=$(date +%s)
psql -q -v ON_ERROR_STOP=1 < fk.sql
t2=$(date +%s)
psql -q -v ON_ERROR_STOP=1 -c "CHECKPOINT"
t3=$(date +%s)
bytes=$(psql -Atc "select sum(pg_total_relation_size(c.oid)) from pg_class c join pg_namespace n on n.oid=c.relnamespace where n.nspname='public' and c.relkind='r'")
segs=$(python3 gen.py count "$F" "$T" | python3 -c 'import json,sys; print(json.load(sys.stdin)["segments"])')
echo "{\"target\":\"pg\",\"customers\":$((T-F)),\"segments\":$segs,\"copy_s\":$((t1-t0)),\"fk_s\":$((t2-t1)),\"checkpoint_s\":$((t3-t2)),\"bytes\":$bytes,\"bytes_per_segment\":$((bytes/segs))}"
