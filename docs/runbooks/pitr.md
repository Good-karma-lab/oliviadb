<!-- SPDX-License-Identifier: Apache-2.0 -->
# 3. Point-in-time recovery

## When to use it

A bad batch, a bad deployment or a mistaken delete damaged the data, and the last nightly
backup is too old: you want the data **as it was at a given moment** between two backups, for
example the minute before a bulk load started.

If the last backup is recent enough, [restore it](backup-restore.md) instead: it is simpler.

## Prerequisites

* **The baseline was taken before the incident.** Point-in-time recovery cannot be started
  afterwards: it needs a baseline and the write-ahead logs (WALs) kept since. If you have
  none, you can only restore the nightly backup.
* A short stop of the server for the baseline and for each log seal (the commands use local
  file access, not an admin API).
* Disk for **all** WAL written since the baseline, not just the live data, including offline
  sorted loads.
* The baseline and the sealed archives kept on **separate storage** from the data.
* The current `master.key` and keys of the server directory (the restore takes `--keys-from`;
  see step 5).
* A way to name the moment: a time in UTC (Unix milliseconds), or a version printed by the
  tools. The [audit log](../operations.md#the-audit-log) gives `ts_ms` for every request.

## Basics

A tree keeps a write-ahead log of every commit. Normally the server retires a log once its
contents are in tables. With **WAL retention** on, it keeps them. Three commands make the
recovery:

| Command | What it does | Server |
|---|---|---|
| `oliviadb pitr begin` | takes a **baseline** (a full copy at a version) and turns WAL retention on | stopped |
| `oliviadb pitr archive` | checks and **seals** the retained logs into an archive directory; the recovery point is the last seal | stopped |
| `oliviadb pitr restore` | builds a **new** directory from the baseline and the archive, cut at a version or a time | any (separate directory) |

`oliviadb pitr verify` compares a restored copy with a reference, and `oliviadb pitr end`
turns retention off. Everything the commands produce is separate from the live database; you
swap it in yourself.

<figure class="olv-diagram" markdown>

--8<-- "docs/assets/diagrams/rb-pitr.svg"

<figcaption>The baseline and the sealed logs are the inputs; the restore cuts them at a moment before the incident into a new directory, which is checked before it replaces the live one</figcaption>
</figure>

!!! warning "The recovery point is the last seal"
    Commits after the last `pitr archive` are in the live WAL only. If the disk fails, they
    are lost. Seal often enough for your tolerance. The example uses the same server dir for
    the restore's keys; for a disk failure, keep the keys' backup apart ([backup](backup-restore.md)).

## Steps

Each step ends with an **Ask your agent** box: the same step as an instruction for a coding agent
with the `oliviadb-operate` skill, including how it must check its own work.

The example uses a scratch server and one fact
that a "bad batch" overwrites.


### 1. A server and a fact

<!-- test: guide-rb-pitr/01-server.sh -->
```sh
(umask 077; openssl rand -hex 24 > ops-key)
cat > config.json <<EOF
{"listen": "127.0.0.1:8080", "dir": "data", "audit_log": "audit.log",
 "api_keys": [{"sha256": "$(oliviadb-server --hash-key "$(cat ops-key)")",
               "tenant": "acme", "principal": "ops", "profiles": ["read", "memory", "admin"]}]}
EOF
cat > start.sh <<'EOS'
oliviadb-server --config "${1:-config.json}" >> server.log 2>&1 &
echo $! > oliviadb.pid
for i in $(seq 150); do curl -fsS http://127.0.0.1:8080/readyz >/dev/null 2>&1 && exit 0; sleep 0.2; done
echo "the server did not start: see server.log" >&2; exit 1
EOS
cat > stop.sh <<'EOS'
kill "$(cat oliviadb.pid)"
for i in $(seq 150); do kill -0 "$(cat oliviadb.pid)" 2>/dev/null || exit 0; sleep 0.2; done
echo "the server did not stop" >&2; exit 1
EOS
cat > rem.sh <<'EOS'
# rem.sh STEP CITY: remember that Ann Lee lives in CITY
curl -fsS -H "Authorization: Bearer $(cat ops-key)" -H 'Content-Type: application/json' \
  http://127.0.0.1:8080/v1/memory/remember -d "{\"step_id\": \"$1\", \"thread\": \"t1\",
  \"text\": \"Ann Lee moved to $2.\", \"entities\": [\"Ann Lee\"],
  \"facts\": [{\"entity\": \"Ann Lee\", \"attr\": \"city\", \"value\": \"$2\"}]}" > /dev/null
EOS
sh start.sh
sh rem.sh s1 Lyon
```

### 2. Take the baseline, then restart with retention

Stop the server, take the baseline, start it again. `pitr begin` turns WAL retention on in the
data directory, so the next start keeps the logs:

<!-- test: guide-rb-pitr/02-baseline.sh -->
```sh
sh stop.sh
oliviadb pitr begin --server-dir data --out baseline
sh start.sh
```

```text
baseline version 117785722457489407; WAL retention enabled
```

| Switch | Means |
|---|---|
| `--server-dir DIR` | all three server trees: durable memory, session memory, and state with the native aggregates |
| `--store DIR [--map DBD=DIR]...` | a DL/I system and each mapped store; combine with `--server-dir` to cover both, and use the same mapping at every cut |
| `--out BASE` | the new baseline directory; its parent must exist |

**Verify:** the line says `WAL retention enabled`. Keep the baseline on separate storage.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, prepare point-in-time recovery for our OliviaDB server
    (steps 1 and 2 of docs/runbooks/pitr.md): stop it, take the baseline with oliviadb pitr
    begin --server-dir DIR --out BASELINE on a different disk, start it again and wait for
    /readyz. Then schedule a log seal (stop, oliviadb pitr archive, start) every N hours that I
    choose. Verify: pitr begin printed "WAL retention enabled", and every seal prints "archived
    through version V". Tell me the recovery point after each seal.
    ```

### 3. The incident

Normal life goes on, then a bad batch overwrites the data. The clock is read **between** the
good write and the bad batch, with a second of margin on each side:

<!-- test: guide-rb-pitr/03-incident.sh -->
```sh
sh rem.sh s2 Oslo
sleep 1
python3 -c 'import time; print(int(time.time() * 1000))' > before-incident.ms
sleep 1
# The bad batch (stands in for a bulk load that wrote the wrong values).
for i in 1 2 3; do sh rem.sh "bad-$i" Rome; done
curl -fsS -H "Authorization: Bearer $(cat ops-key)" -H 'Content-Type: application/json' \
  http://127.0.0.1:8080/v1/memory/recall -d '{"query": "Where does Ann Lee live?", "budget": 100}' \
  | grep -o 'Ann Lee location: [A-Za-z]*'
cat before-incident.ms
```

```text
Ann Lee location: Rome
1797267498402
```

In a real incident you do not have that file. Take the time from facts: the start time of the
load (your job log), or the `ts_ms` of the first bad request in the audit log
(`{"ts_ms":1797267499123,"method":"POST","path":"/v1/memory/remember",...}`), minus a margin.
Read it from the log with `grep` or `jq` on the `ts_ms` field. `--timestamp-ms` is inclusive, so
the recovery contains commits made at that millisecond or before.

!!! info "Bulk loads"
    Online bulk loads (`oliviadb bulk load`, `oliviadb import`) and online reorganisation write
    through the ordinary WAL and table paths, so recovery treats them like any commit. An offline
    sorted load (`oliviadb load`, DL/I) builds tables directly while retention is on, and also
    streams its entries into a retained log generation, so a cut **before** it leaves it out.
    Bounded memory records of up to 4 MiB are used. Multi-version historical bulk rebuilds are
    refused until `pitr end`. Budget disk for all of it ([operations, point in
    time](../operations.md#recover-to-a-point-in-time)).

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, find the moment just before the bad bulk load in our OliviaDB
    server: read audit.log for the first request of the load (its ts_ms and path), subtract one
    second, and give me that Unix millisecond time and its UTC date. Do not change anything. Tell me
    how you decided, and which seal covers that time.
    ```

### 4. Stop the server and seal the log

<!-- test: guide-rb-pitr/04-seal.sh -->
```sh
sh stop.sh
oliviadb pitr archive --server-dir data --backup baseline --out log
```

```text
archived through version 117785722846052351: 11375 WAL bytes in 67 ms
```

`--backup BASE` names the baseline the archive belongs to and `--out LOG` the archive directory.
Archive directories are **cumulative, not chained**: the newest seal contains everything, so
keep the newest and the baseline. The WAL files of the live directory are not a substitute: the
archive is checked and sealed.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, seal the log of our OliviaDB server now: stop it with SIGTERM
    and wait until it is gone, run oliviadb pitr archive --server-dir DIR --backup BASELINE --out
    /backup/pitr/log-$(date +%Y%m%d%H%M), copy the archive to the second site, and do not start the
    server again until I say so (it is the incident). Verify the line "archived through version V".
    ```

### 5. Restore to the moment before the incident

`restore` builds a new directory. For a server directory the keys are not in the log: give the
current key state of the server directory with `--keys-from` (the directory that holds
`master.key` and `memory/keys`). **Never** give keys from before an erasure: that would bring
an erased person's key back.

<!-- test: guide-rb-pitr/05-restore.sh -->
```sh
oliviadb pitr restore --backup baseline --log log --timestamp-ms "$(cat before-incident.ms)" \
  --out recovered --keys-from data
oliviadb check --server-dir recovered | tail -1
```

```text
restored version 117785722775339007: 1 WAL batches in 154 ms
result: clean
```

| Switch | Means |
|---|---|
| `--backup BASE`, `--log LOG` | the baseline and the archive sealed from it |
| `--at VERSION` | an exact version, as the tools print it |
| `--timestamp-ms MS` | inclusive Unix epoch milliseconds (UTC) on the recorded clock; give this **or** `--at`, not both |
| `--out NEW` | the new directory; it must not exist |
| `--keys-from DIR` | for a server restore: the separately kept, **current** key state in the server directory layout (required for a server restore, refused for a store-only one) |

For a combined restore (server trees and DL/I stores) the server trees go under `NEW/memory`;
`NEW/RECOVERY.json` names the mapped DL/I tree ordinals under `NEW/dli`: point the configuration
at them.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, restore our OliviaDB data to just before the bad load:
    oliviadb pitr restore --backup BASELINE --log LOG --timestamp-ms MS --out /srv/recovered
    --keys-from /var/lib/oliviadb (current keys, never older), then oliviadb check --server-dir
    /srv/recovered. Do not touch the live directory. Verify: restore printed "restored version V",
    check says clean.
    ```

### 6. Verify, compare with the application, and swap in

First prove the content. If you took a reference copy of the live data at that moment, `oliviadb
pitr verify --restored recovered --server-dir REFERENCE` reports the records that match or exits
with an error; without a reference, ask the application's own questions of a server on the
recovered directory, on another port. Then swap it in:

<!-- test: guide-rb-pitr/06-swap.sh -->
```sh
mv data data.bad && mv recovered data
sh start.sh
curl -fsS -H "Authorization: Bearer $(cat ops-key)" -H 'Content-Type: application/json' \
  http://127.0.0.1:8080/v1/memory/recall -d '{"query": "Where does Ann Lee live?", "budget": 200}' > after.json
grep -o 'Ann Lee location: Oslo' after.json
! grep -q 'location: Rome' after.json && echo "the bad batch is gone"
sh stop.sh
oliviadb pitr end --server-dir data.bad --backup baseline
```

```text
Ann Lee location: Oslo
the bad batch is gone
WAL retention disabled
```

`pitr end` turns retention off in the directory you give it (here the old, damaged one; keep
that directory until you have decided it is not needed, it still holds everything). The recovered directory
has no retention: **take a new baseline** (`pitr begin` on it) to be able to recover again from
now on.

What the restored data does not hold: the commits after the moment you named, including good
ones. Replay them from the source if you can. Keep the audit log of the period: it names the
requests.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, swap the recovered OliviaDB directory in: start a server on
    /srv/recovered on another port, run our application's read checks and GET /v1/admin/check, then
    stop the live server, move data to data.bad and /srv/recovered to data, start, wait for /readyz,
    and take a new baseline with pitr begin. Keep data.bad. Report each check's result.
    ```

## What can go wrong

| You see | Cause | Do |
|---|---|---|
| `--keys-from is required for a server restore` | a server baseline needs the keys | give `--keys-from` the server directory |
| `incomplete WAL coverage` | the archive does not reach the version asked for, or a log is missing | seal again (`pitr archive`) after stopping the server; ask for a version at or below the seal |
| `pitr restore`: the target exists | `--out` must be new | pick a new directory |
| the data is missing something good | the cut was too early | restore again with a later `--timestamp-ms` or `--at` (the archive is not changed) |
| `begin` or `archive` fails because the store is in use | a server or program still holds a tree | stop every owner of the listed trees |
| the disk fills | retained WAL since the baseline grows without bound | seal and copy away, `pitr end` when you no longer need it, or take a new baseline |

Limits: the procedure is for single-node storage; it does not restore cluster control state. The
recovery point after a source disk failure is the last successful seal.

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-operate skill, rehearse point-in-time recovery for our OliviaDB server on a
    scratch copy, following docs/runbooks/pitr.md: baseline, a known good write, a recorded
    timestamp, a bad write, a seal, a restore at the timestamp with --keys-from, oliviadb check
    --server-dir, a server on the result, and a read that shows the good value and not the bad one.
    Time each step and report it. Never touch the live directory.
    ```
