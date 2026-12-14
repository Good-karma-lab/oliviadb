#!/bin/bash
# SPDX-License-Identifier: Apache-2.0
# Loads roots [FROM, TO) of BANK3 (gen3.py) into the PostgreSQL of compose.yml with COPY through FIFOs,
# in WORKERS parallel slices (default 4), then the foreign keys and ANALYZE; one JSON line with the times.
# The tables of BANK2 stay as they are.
#   load_pg3.sh FROM TO
set -euo pipefail
cd "$(dirname "$0")"
PGC=${PGC:-oliviadb-bank2-pg}; WORKERS=${WORKERS:-4}
psql() { docker exec -i "$PGC" psql -U bench bench "$@"; }
F=$1 T=$2
python3 gen3.py ddl | psql -q -v ON_ERROR_STOP=1
tabs=$(python3 -c 'import gen3; print(" ".join(gen3.TABLE.values()))')
D=$(mktemp -d); trap 'rm -rf "$D"' EXIT
t0=$(date +%s); pids=()
step=$(( (T - F + WORKERS - 1) / WORKERS ))
for w in $(seq 0 $((WORKERS - 1))); do
  lo=$((F + w * step)); hi=$((lo + step)); [ $hi -le $T ] || hi=$T; [ $lo -lt $hi ] || continue
  mkdir "$D/$w"
  for t in $tabs; do mkfifo "$D/$w/$t.csv"; psql -q -v ON_ERROR_STOP=1 -c "COPY $t FROM STDIN (FORMAT csv)" < "$D/$w/$t.csv" & pids+=($!); done
  python3 gen3.py csvall "$D/$w" "$lo" "$hi" & pids+=($!)
done
for p in "${pids[@]}"; do wait "$p"; done
t1=$(date +%s)
python3 gen3.py fk | psql -q -v ON_ERROR_STOP=1
t2=$(date +%s)
psql -q -v ON_ERROR_STOP=1 -c "CHECKPOINT"
bytes=$(psql -Atc "select sum(pg_total_relation_size(c.oid)) from pg_class c where c.relname in ($(python3 -c 'import gen3; print(",".join("\x27"+t+"\x27" for t in gen3.TABLE.values()))'))")
segs=null; [ $((T - F)) -gt 2000 ] || segs=$(python3 gen3.py count "$F" "$T" | python3 -c 'import json,sys; print(json.load(sys.stdin)["segments"])')
echo "{\"target\":\"pg\",\"db\":\"bank3\",\"roots\":$((T-F)),\"segments\":$segs,\"copy_s\":$((t1-t0)),\"fk_s\":$((t2-t1)),\"bytes\":$bytes}"
