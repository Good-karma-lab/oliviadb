<!-- SPDX-License-Identifier: Apache-2.0 -->
# Data migrations

`oliviadb schema plan` refuses to change the type of a field (`decimal(18,2)` to `decimal(18,4)`,
a string to a number): the stored values were written in the old type. What it asks you to do is
**add a new field with a new number and copy the values**. The schema half of that is `plan` and
`apply`. This page is the other half: `oliviadb migrate`, a runner that copies the values in pages,
without losing a write, can be stopped and started again, and remembers what it did.

## What it is for

* A field changes type or scale: add `balance_v2`, copy `balance` into it, switch the code to
  `balance_v2`, drop `balance` later.
* A value is computed again, or moved from one field to another.
* Every environment (a laptop, staging, production) must run the same steps once, in order.

<figure class="olv-diagram" markdown>

--8<-- "docs/assets/diagrams/migrations.svg"

<figcaption>The runner reads a page of nodes, copies each value with a check on the old one, records the last node in the database, and goes on; a killed run starts again from the record</figcaption>
</figure>

## How it works

A **step** is a file `NAME.step` in a directory (`migrations/V001_balance_v2.step`) holding one
statement:

```text
for Customer/Account set balance_v2 = balance where balance_v2 = default
```

* `for Customer/Account` names the type whose nodes are copied: the aggregate and the child types
  down to it. The runner lists the aggregate, then the children of each node, page by page.
* `set balance_v2 = balance` copies the old field's value into the new one. Both fields must
  exist in the deployed schema and in the profile the key belongs to (`get` shows both,
  `update ... fields(balance_v2)` allows the write).
* `where balance_v2 = default` (optional) copies only into nodes whose new field still holds the
  type's default (empty, `0`, `false`); without it a node is copied whenever the two values differ.
  A node whose values are already equal (`12.50` and `12.5000` are equal) is left alone.

Steps run in the order of their file names. For each one the runner:

1. reads its record from the database (agent state, namespace `migrations`, key the step's name).
   A step recorded `done` is **not run again**; one recorded `running` **resumes** after the last
   node it recorded; a step whose text changed since it was recorded is refused (a change is a new
   step, `V002_...`);
2. copies each node of a page with one transaction: `check` that the old field is still the value read,
   then `update` the new field. If a writer changed the old field meanwhile, the check fails
   (412), the runner reads the node again and copies the new value: **a concurrent writer is
   never overwritten**. A node deleted meanwhile is skipped;
3. records the position after every page (`status: running`, `cursor`: the path of the last node
   copied, counts), and at the end `status: done` with the counts and the database version of the
   last write.

A request answered 429, 502, 503 or 504, or not at all, is sent again after a wait that doubles. A node
whose old field keeps changing under the copy (eight tries) stops the step with an error that
names it: stop that writer or copy later.

## Run it

```sh
export OLIVIADB_KEY=...                   # an API key whose profile may read, list and update (or --key-file FILE)
oliviadb migrate --server https://localhost:8443 --ca oliviadb-ca.pem --dir migrations --dry-run
oliviadb migrate --server https://localhost:8443 --ca oliviadb-ca.pem --dir migrations --concurrency 4
```

`--dry-run` reads everything and prints how many nodes **would** be copied and how many already hold
the value; it writes nothing, not even the record, so the real run starts at the beginning.
Progress goes to standard error, one line per page; the result, one line per step, to standard
output (`--json` for a machine). `--page N` sets the nodes read per page (1 to 1000, default 100; without `--page`, a profile whose `list ... limit N` grants fewer nodes per call is read with N),
`--ca FILE` trusts a certificate (default: the system's roots; over `https://` the server's certificate must be one of them, a different one is refused), `--concurrency N` copies N nodes of a page at the same time (1 to 64, default 1). Exit code 0: every step is applied
(or was); 3: a step failed (its record keeps the position, run the command again).

A page is the unit of work. With `--concurrency N` the runner copies the nodes of one page with N
threads, each with its own connections, and records the position only after **every** node of the
page is done, so a record still means "every node up to this one is copied": a run killed in
the middle of a page starts that page again and the nodes already copied are left alone. Each copy is
still its own guarded transaction (`check` the old value, then `update`), so threads and
concurrent writers cannot overwrite one another. The throughput grows with N until the server's
write path is the limit; raise it step by step and watch for 429 answers (they are retried with
back-off). It is safe to start a second runner on the same steps (every copy is guarded and
repeatable), but they do the work twice.

### Try it

A server with the schema below (a decimal field and its wider replacement), three accounts whose new field still holds
its default, and the step from above. The checks after each command are what the
page promises: a dry run writes nothing, the run copies every value, a second run copies nothing.

<!-- test: guide-migrate/shop.olv -->
```text
schema shop version 1
aggregate Account {
  key id: string(6)
  1 balance: decimal(9,2)
  2 balance_v2: decimal(9,4)
}
profile app for service "svc" {
  get Account/{id}
  list Account limit 1000
  insert Account
  update Account/{id} fields(balance, balance_v2)
}
```

<!-- test: guide-migrate/migrations/V001_balance_v2.step -->
```text
for Account set balance_v2 = balance where balance_v2 = default
```

<!-- test: guide-migrate/01-run.sh -->
```sh
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 365 \
  -subj /CN=localhost -addext subjectAltName=DNS:localhost,IP:127.0.0.1 \
  -addext basicConstraints=critical,CA:FALSE -addext extendedKeyUsage=serverAuth \
  -keyout server.key -out server.pem 2>/dev/null
(umask 077; openssl rand -hex 24 > api-key)
cat > config.json <<EOF2
{"listen": "127.0.0.1:8443", "dir": "data", "tls": {"cert": "server.pem", "key": "server.key"},
 "schema": "shop.olv",
 "api_keys": [{"sha256": "$(oliviadb-server --hash-key "$(cat api-key)")", "tenant": "shop",
               "principal": "svc", "profiles": ["read", "memory"]}]}
EOF2
oliviadb-server --config config.json >> server.log 2>&1 &
echo $! > oliviadb.pid
until curl -fsS --cacert server.pem https://localhost:8443/readyz; do sleep 0.2; done
for i in 1 2 3; do
  curl -fsS --cacert server.pem -X POST "https://localhost:8443/v1/aggregates/Account/A00$i" \
    -H "Authorization: Token $(cat api-key)" -H 'content-type: application/json' \
    -d "{\"fields\": {\"balance\": \"$i.50\", \"balance_v2\": \"0.0000\"}}" > /dev/null
done
```

<!-- test: guide-migrate/02-dry-run.sh -->
```sh
export OLIVIADB_KEY=$(cat api-key)
oliviadb migrate --server https://127.0.0.1:8443 --ca server.pem --dir migrations --dry-run | tee dry.txt
grep -q 'V001_balance_v2' dry.txt
# Nothing was written: the new field still holds its default.
curl -fsS --cacert server.pem "https://localhost:8443/v1/aggregates/Account/A001" \
  -H "Authorization: Token $OLIVIADB_KEY" | tee a1.json
grep -q '"balance_v2":"0.0000"' a1.json
```

<!-- test: guide-migrate/03-migrate.sh -->
```sh
export OLIVIADB_KEY=$(cat api-key)
oliviadb migrate --server https://127.0.0.1:8443 --ca server.pem --dir migrations | tee run1.txt
for i in 1 2 3; do
  curl -fsS --cacert server.pem "https://localhost:8443/v1/aggregates/Account/A00$i" \
    -H "Authorization: Token $OLIVIADB_KEY" > a$i.json
  grep -q "\"balance\":\"$i.50\"" a$i.json
  grep -q "\"balance_v2\":\"$i.5000\"" a$i.json
done
# The same command again: the step is recorded as done, nothing is run twice.
oliviadb migrate --server https://127.0.0.1:8443 --ca server.pem --dir migrations | tee run2.txt
grep -qi 'done\|already' run2.txt
```

### The dual-write period

The runner makes the copy safe against writers that still write only the old field. A writer that
**only writes the old field after the copy** leaves the new one stale, so a migration is four
steps:

1. `schema apply` adds the new field (a compatible change, written with its default).
2. Deploy code that writes **both** fields (the new value in both) and still reads the old one.
3. `oliviadb migrate` copies the values of the nodes written before step 2.
4. Deploy code that reads and writes only the new field. Later, drop the old one.

!!! agent "Ask your agent"
    ```text
    Use the oliviadb skill. My Account.balance is decimal(18,2) and must become decimal(18,4).
    Write the schema change (a new field with a new number), the profile grants the migration
    needs, and migrations/V001_balance_v2.step. Run `oliviadb schema plan`, then
    `oliviadb migrate --dry-run`, then the real run, and check that every account's balance_v2
    equals its balance.
    ```

## Switches and limits

* Everything is a flag of `oliviadb migrate`; there is no server setting. The runner talks HTTP or
  HTTPS (`--ca` for a private authority), not the native protocol. The key comes from `--key-file`
  or the variable `OLIVIADB_KEY`, and needs the `memory` profile for the record (agent state) besides the
  `read` profile.
* The record is the agent-state document `migrations/<step name>`; read it with
  `POST /v1/state/get` (`{"namespace": ["migrations"], "key": "V001_balance_v2"}`). To run a step <!-- gitleaks:allow -->
  again, delete the document (`POST /v1/state/delete`).
* A `.step` file is a data step. A schema change is a `.olv` step (next section), or by hand
  `oliviadb schema apply NEW --store DIR`: the server has no network call that changes the schema, and
  `schema apply` opens the store itself, which a running server holds locked, so a release is **stop the
  server, apply the schema, start the server (with the same schema file), `oliviadb migrate`**. The deployed
  schema is recorded in the store, so a restart does not bring an older one back: a server started with a
  schema file older than the version the offline step deployed (or one that breaks it) refuses to start and
  names both versions. A copy that is more than `new = old`
(a computed value, a lookup in another table) is written in your language with the typed client,
as below.

## Schema steps in the same migration

A file `NAME.olv` in the directory is a **schema step**: a schema file (the whole schema at its new
version, as for `oliviadb schema apply`). Steps run in the order of their file names whatever their
kind, so one directory holds the whole versioned migration:

```text
migrations/V001_balance_v2.olv      adds the field balance_v2 (schema version 2)
migrations/V002_copy_balance.step   for Customer/Account set balance_v2 = balance where balance_v2 = default
migrations/V003_drop_old.olv        a later schema version
```

Schema steps are **offline**. They are applied to the store directory with the server stopped, as
`oliviadb schema apply` does; there is no call of the network API that deploys a schema. Data steps need
the server. So the migration is run in turns, and each run stops, with exit code **4** and a message that
says what to do, at the first step that belongs to the other kind of run:

```sh
# 1. server stopped: plan and apply the schema steps up to the first data step
oliviadb migrate --dir migrations --store /var/lib/oliviadb/data
# 2. server started: run the data steps up to the next schema step
oliviadb migrate --dir migrations --store /var/lib/oliviadb/data --server https://localhost:8443 --ca oliviadb-ca.pem
# ... repeat 1 and 2 until the exit code is 0
```

With `--server` the store is not opened (the server holds it); `--store` names the directory whose history
is read. Without `--server` no data step is run.

* **Plan.** A schema step is planned against the schema the store has deployed (an empty store has none, so
  the first step deploys everything), with the rules of `oliviadb schema plan`: new fields, new node types,
  indexes, profiles and enum members are accepted; a changed key, a reused field number, a removed field
  a profile names and the other changes it lists are **refused** (`REFUSED` lines, `plan refused`, exit
  code 2), and the schema version must be above the deployed one. Nothing is applied and nothing is
  recorded for a refused step, so the next run refuses it again.
  `--allow-breaking` applies a refused plan anyway. Use it only for a store whose data the listed changes
  do not touch (an empty one, or a type nobody has written); the stored nodes are not rewritten.
* **History and crash safety.** What a schema step did is recorded in the store's layout registry
  **in the same commit** that deploys its schema, with the hash of the file. After a crash between two
  steps the registry holds a step entirely or not at all; the next run reports the recorded steps as
  `already applied` and goes on with the first one that is not. A schema step whose file changed after it
  was recorded is refused: a change is a new step (`V004_...`). Data steps keep their own history in the
  database, as above.
* **Order.** `DIR/migrations.json` in the store directory mirrors the recorded schema steps and the data
  steps finished, so a run with the server up can tell that an earlier schema step was applied without
  opening the store, and a run of schema steps can pass a data step that is done. It is only a mirror
  (written after the registry; if it is lost, the next offline run rebuilds the schema half), and where it
  lags a run stops with exit 4 rather than go on.
* **Dry run.** `--dry-run` prints the plan of the first schema step that is not applied and stops there
  (what follows depends on it); data steps are counted as above. Nothing is written.

## A step in your language

The runner's recipe is three moves, and they are the same in every typed client: **list** the
type in pages at one snapshot, for each node **check** the old value and **update** the new field in one
transaction, and when the check fails (a 412 whose members name the field: a writer got there
first) read the node again and copy what it holds now. The `check` names **both** fields, the one
read from and the one written to (`{"where": {"old": v1, "new": v2}}`), so a writer that has set the
new field meanwhile is not overwritten either: the 412 names whichever changed and the step reads
the node again. (A field that reads as `null` cannot be named in a `check`; give it a default first.) Keep the position (the last node done) in
your own record, as `oliviadb migrate` does in the `migrations` namespace of agent state, so that
a stopped run goes on. A page is the unit: finish the page, then record its last node.

**Back off, whatever the language.** A bulk run is the one caller that can fill a server's write
path. Answers `429` (rate limit, with `Retry-After`) and `503` (busy or not primary, retryable) mean
"later": wait the `Retry-After` seconds when it is given, else a delay that doubles from 250 ms
up to a few seconds, and send the same request again; the typed clients' HTTP layer does this
for you up to their retry time. A `413` is not "later": cut the transaction smaller. A `504`
(outcome unknown) is not retried blindly: read the node, then decide. Raise the number of
parallel requests step by step and stop raising it at the first `429`.

=== "Rust"

    ```rust
    // Account has balance (decimal(18,2)) and balance_v2 (decimal(18,4)); the profile lists
    // Account, shows both fields and updates balance_v2.
    for acct in db.list(Account::all()).limit(100).iter() {
        let a = acct?;
        let path = a.node().expect("read from the server");
        for _ in 0..8 {
            let old = db.get(path.clone()).send()?.balance;
            let r = db.txn(|t| {
                t.check(path.clone(), |w| w.balance(old.clone()))?;
                t.update(path.clone(), AccountPatch::new().set_balance_v2(old.clone()))
            });
            match r {
                Ok(_) => break,
                Err(e) if e.status() == Some(412) => continue, // a writer changed balance: read again
                Err(e) => return Err(e),
            }
        }
    }
    ```

    `iter()` reads every page at the first page's version and ends after the last; to resume, start
    with `.after(Cursor::next(&saved))` and save `page.next` from `send()` instead when you want the
    position of a page. Several threads: share the `Db` (`Arc<Db>`) and give each thread its
    part of a page, as `--concurrency` does.

=== "Java"

    ```java
    for (Account a : db.list(Account.all()).limit(100).all()) {
        var path = a.node();
        for (int tries = 0; tries < 8; tries++) {
            try {
                BigDecimal old = db.get(path).send().balance();
                db.txn(t -> {
                    t.check(path, w -> w.balance(old));
                    t.update(path, p -> p.setBalanceV2(old));
                });
                break;
            } catch (OliviaDbException e) {
                if (e.status() != 412) throw e; // a 412: a writer changed balance; read it again
            }
        }
    }
    ```

    `all()` is an `Iterable` over every page at one snapshot; to resume use `.afterNext(saved)` and
    keep `page.next()` of `send()`. For threads use an `ExecutorService` over the nodes of one
    page and wait for all of them before you record the page.

=== "TypeScript"

    ```ts
    for await (const page of db.pages(Account.all(), { limit: 100 })) {
      await Promise.all(page.nodes.map(async (a) => {
        const path = a.node();
        for (let tries = 0; tries < 8; tries++) {
          const old = (await db.get(path)).balance;
          try {
            await db.txn((t) => {
              t.check(path, { balance: old });
              t.update(path, { set: { balanceV2: old } });
            });
            return;
          } catch (e) {
            if (!(e instanceof OliviaDbError && e.status === 412)) throw e; // read it again
          }
        }
      }));
      saved = page.next; // the position: every node of this page is done
    }
    ```

    `Promise.all` over the page is the concurrency; keep it to the nodes of one page, and resume with
    `db.pages(coll, { after: { next: saved } })`.

=== "Python"

    ```python
    for page in db.list_pages(Account.all(), limit=100):
        for a in page.nodes:
            for _ in range(8):
                old = db.get(a.node()).balance
                try:
                    with db.txn() as t:
                        t.check(a.node(), {"balance": old})
                        t.update(a.node(), Account.Patch(balance_v2=old))
                    break
                except PreconditionFailedError:
                    continue   # a writer changed balance: read it again
    ```

Whatever the language, run the step against a copy of the data first, count with a typed `count()`
(`db.list(..).count()`, `db.count(..)`) how many nodes still differ, and keep the dual-write period
above: the recipe copies what exists, not what is written later.

## Resume a backfill of your own after a crash

`iter()`, `all()`, `listAll` and `list_all` read the type as one snapshot and start again from the
beginning. A script that must go on after a crash walks the type **a page at a time** instead, and
keeps the page's `next` as its checkpoint: when the page's nodes are done, store `next` (a file, a
row, an agent-state key); on start, read it back and give it to the listing. The walk does not pin
`as_of` (the profile need not allow it): a cursor is a key position, so nodes written meanwhile that
sort after it are read, and the nodes the loop itself updates are not read again. A crash between the
work of a page and the store of its `next` repeats that page, so make the work of a page idempotent
(the `check` of the recipe above does that). Every language fails a `next` that does not advance
instead of looping.

=== "Rust"

    ```rust
    let mut list = db.list(Account::all()).limit(100);
    if let Some(token) = stored() {
        list = list.resume(&token);
    }
    for page in list.pages() {
        let page = page?;
        // ... the recipe above, for each of page.nodes ...
        if let Some(next) = &page.next {
            store(next);
        }
    }
    ```

=== "Java"

    ```java
    ListReq<Account> list = db.list(Account.all()).limit(100);
    String token = stored(); // null on the first run
    for (Page<Account> page : (token == null ? list : list.resume(token)).pages()) {
        // ... the recipe above, for each of page.nodes() ...
        if (page.next() != null) {
            store(page.next());
        }
    }
    ```

=== "TypeScript"

    ```ts
    const token = stored(); // undefined on the first run
    const o = { limit: 100, after: token === undefined ? undefined : { next: token } };
    for await (const page of db.pages(Accounts, o, { snapshot: false })) {
      // ... the recipe above, for each of page.nodes ...
      if (page.next !== undefined) store(page.next);
    }
    ```

=== "Python"

    ```python
    for page in db.list_pages(Account.all(), limit=100, snapshot=False, resume=stored()):
        ...  # the recipe above, for each of page.nodes
        if page.next is not None:
            store(str(page.next))
    ```
