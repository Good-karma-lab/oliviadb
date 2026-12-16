# Testing against OliviaDB

A test of code that uses OliviaDB needs a real server: schemas, access profiles, transactions
and retries are the server's work, and a fake would test the fake. A server in a container
starts in about two seconds, so each test class can have its own.

The test libraries do what every project's test setup had to do by hand: make a certificate
the clients trust, make API keys and write the configuration with the schema, choose ports and
keep them across a restart, wait until the server is ready, restart it with another schema,
run the `oliviadb` command in the same container, and remove everything afterwards.

<figure class="olv-diagram" markdown>

--8<-- "docs/assets/diagrams/testing.svg"

<figcaption>The test's setup builds the configuration; the server runs in a container; the clients it hands out trust the container's certificate</figcaption>
</figure>

## Three ways to a server in a test

| Way | Starts in | Data survives a restart | Needs |
| --- | --- | --- | --- |
| **Container** (`OliviaDbContainer`) | about two seconds | yes (the container's directory) | Docker and the image |
| **Ephemeral container** (`OliviaDbContainer` with `ephemeral`) | about the same; a write costs no sync | no, and `restartWith` is refused | Docker and an image of 0.5.0 or newer |
| **In process, Rust** (`oliviadb-embedded`) | no process to start | not applicable | the crate; no Docker, no socket |

Take the container when the test restarts the server or evolves the schema, the ephemeral container for
everything else that runs in a container, and the in-process mode for a Rust service's own tests. The same
ephemeral server also runs without Docker: see [An ephemeral server](#an-ephemeral-server).

## What you need

Docker (or a compatible daemon) and an image of the server, `ghcr.io/oliviadb/oliviadb:0.5.5`
or one you built ([Docker](docker.md)). The libraries below run the image's `oliviadb-server`
with a configuration of their own, so the image's start variables (`OLIVIADB_*`) do not apply.

| Language | Library | Needs |
| --- | --- | --- |
| Java | `com.olivia-db:oliviadb-testcontainers` (`OliviaDbContainer`, a Testcontainers module) | Testcontainers 2.x |
| Python | `oliviadb.testing.OliviaDbContainer` in the `oliviadb` package | the `docker` command; no other package |
| JavaScript | `@olivia-db/client/testing` (`OliviaDbContainer`) | the `docker` command; no other package |
| Rust | `oliviadb::testing::OliviaDbContainer` (feature `testing` of the `oliviadb` crate) | the `docker` command; no other crate |

All four have the same calls: the schema, keys for the principals the test acts as, `start`,
a client of each protocol per principal, `restartWith(schema)`, `cli(...)` and `stop`.

## Java

```java
@Container
static OliviaDbContainer db = new OliviaDbContainer("ghcr.io/oliviadb/oliviadb:0.5.5")
        .withSchema(Path.of("src/main/resources/ledger.olv"))
        .withKey("teller", Map.of())                       // principal, attributes
        .withKey("support", Map.of("branch", "B1"));

@Test
void postsAnEntry() {
    try (NativeClient c = db.connect("teller")) { /* the generated typed DSL runs on it */ }
    OliviaDbClient h = db.http("teller");
}
```

* `withKey(principal, attrs)` makes a random key with the profiles `read` and `memory`;
  `withKey(tenant, principal, attrs, profiles)` another tenant or the `admin` profile. The key is
  read back with `db.key("teller")`. Keys belong to the configuration: they are given before the
  container starts.
* `db.restartWith(Path.of("ledger-v2.olv"))` stops the server, gives it the new schema and
  starts it on the same data, ports and keys. A refused schema fails the call with the server's
  message and its last log lines.
* `db.cli("schema", "plan", "/data/schema.olv", "--against", "/data/store")` runs the
  `oliviadb` command in the container; the result has the exit code and both outputs. The
  schema is at `/data/schema.olv` and the server's directory at `/data/store`.
* Every container has its own data. For fast per-test isolation without restarting the container,
  `db.freshTenant("teller")` mints an ephemeral ES256 bearer JWT for a new tenant (`test-1`,
  `test-2`, ...) using a test key set configured in the container automatically, and returns a
  `TenantSession` with `http()`, `connect()`, and `loadNdjson(...)`.
* **NDJSON fixtures.** `db.loadNdjson("teller", Path.of("fixtures/accounts.ndjson"))`,
  `session.loadNdjson(...)`, or `OliviaDbFixtures.loadNdjson(httpClient, ...)` seeds through
  `POST /v1/txn` (one JSON operation per line, skipping blank lines and `#` comments) in atomic
  batches of 16 operations by default (or an explicit batch size matching `txn scope cross max N`).
  Under the default `txn scope aggregate` a transaction may write one aggregate record, so a batch of
  several roots is refused (403, nothing applied) and the loaders of every client, and the in-process
  `Session::load_ndjson`, then send it again as one transaction for each run of operations on the same root (give the fixture grouped by
  root to keep the batches full).
* **Spring Boot `@ServiceConnection`.** With `oliviadb-spring-boot-starter` and
  `spring-boot-testcontainers`, annotating an `OliviaDbContainer` field or `@Bean` with
  `@ServiceConnection` wires `OliviaDbConnectionDetails` (native address, HTTPS URL, CA file,
  and the first key's secret — or `withDefaultPrincipal("support")`) automatically without
  `oliviadb.client.*` test properties; see [Spring Boot](spring.md#testing-with-serviceconnection).

The module is built on Testcontainers 2; with 1.x the Docker Desktop of 2026 is not found.

## Python

```python
from oliviadb.testing import OliviaDbContainer

class LedgerTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.db = OliviaDbContainer("ghcr.io/oliviadb/oliviadb:0.5.5", schema="ledger.olv",
                                   keys={"teller": {}, "support": {"branch": "B1"}}).start()

    @classmethod
    def tearDownClass(cls):
        cls.db.stop()

    def test_post(self):
        with self.db.connect("teller") as native:   # NativeClient
            ...
        http = self.db.http("teller")               # OliviaDbClient
```

With pytest, make the same in a `scope="session"` fixture that yields the started container.

For a tenant of its own per test and a seed from a fixture file:

```python
session = cls.db.fresh_tenant("teller")           # a bearer JWT; no restart, no new key
session.load_ndjson("fixtures/accounts.ndjson")   # POST /v1/txn, 16 operations at a time
with session.http() as http, session.connect() as native: ...
```

## JavaScript

```ts
import { OliviaDbContainer } from "@olivia-db/client/testing";

const db = new OliviaDbContainer("ghcr.io/oliviadb/oliviadb:0.5.5", { schema: "ledger.olv" });
db.addKey("teller");
db.addKey("support", { attrs: { branch: "B1" } });
await db.start();
const http = db.http("teller");
const native = await db.connect("teller");
// ...
db.stop();
```

```ts
const session = db.freshTenant("teller");        // a bearer JWT; no restart, no new key
await session.loadNdjson("fixtures/accounts.ndjson");
const http = session.http();
const native = await session.connect();
```

`@olivia-db/client/testing` imports Node's modules; the client itself does not, so it stays
usable where only `fetch` exists.

## Rust

```toml
[dev-dependencies]
oliviadb = { version = "0.5", features = ["testing"] }
```

```rust
use oliviadb::testing::OliviaDbContainer;

let mut db = OliviaDbContainer::new("ghcr.io/oliviadb/oliviadb:0.5.5").schema("ledger.olv");
db.add_key("teller")?;
db.add_key_with("support", &[("branch", "B1")], &["read", "memory"])?;
db.start()?;                       // keys are configuration: give them before start
let http = db.http("teller")?;     // oliviadb::Client
let native = db.connect("teller")?; // oliviadb::native::Native over TLS
db.restart_with("ledger-v2.olv")?;
let out = db.cli(&["schema", "check", "/data/schema.olv"])?;
```

```rust
let s = db.fresh_tenant("teller", &[], &["read", "memory"])?; // a bearer JWT; no restart, no new key
s.load_ndjson("fixtures/accounts.ndjson", oliviadb::testing::DEFAULT_BATCH_SIZE)?;
let http = s.http()?;
```

The container is removed when `db` is dropped. For a test binary with many tests, start it once
(`std::sync::OnceLock`) and keep it for the process: a `static` is not dropped, so call `stop()`
from the last test or let the daemon's cleanup remove it.

## An ephemeral server

`oliviadb-server` has a mode for tests. Its data is kept in a directory the server makes under the system's
temporary directory when it starts and removes when it ends, **no file or directory is ever synced**, and
every start is an empty store. It needs both of two things in the configuration, so that it cannot be switched
on by accident:

* `"dir": ":memory:"` (the name is a request, not a path: no directory of that name is made), and
* `"ephemeral": true` in the configuration, or `--ephemeral` on the command line.

One without the other is refused at start-up with exit status 2: `":memory:"` without the switch (a
production configuration that picked it up would lose its data at the next restart), and the switch with a
real `dir` or with `dli` databases (it would turn syncs off for data meant to stay). The server writes a
`WARNING: EPHEMERAL mode` line to its log when it starts this way.

A commit is a write into the operating system's cache with no fsync, so nothing is made durable against a
crash of the machine, which is the point. SIGTERM and SIGINT remove the directory after the shutdown; a
SIGKILL leaves it in the temporary directory, where the system's cleanup takes it.

<!-- test: guide-testing/01-start.sh -->
```sh
key=$(head -c 24 /dev/urandom | od -An -tx1 | tr -d ' \n')
echo "$key" > api-key
cat > ephemeral.json <<EOF
{"listen": "127.0.0.1:8443", "dir": ":memory:", "ephemeral": true,
 "api_keys": [{"sha256": "$(oliviadb-server --hash-key "$key")", "tenant": "test",
               "principal": "tester", "profiles": ["read", "memory"]}]}
EOF
oliviadb-server --config ephemeral.json > server.log 2>&1 &
echo $! > oliviadb.pid
for i in $(seq 1 100); do curl -fs http://127.0.0.1:8443/healthz >/dev/null && break; sleep 0.1; done
grep -o 'WARNING: EPHEMERAL mode' server.log
```

<!-- test: guide-testing/01-start.out -->
```text
WARNING: EPHEMERAL mode
```

Without the switch the same file is refused:

<!-- test: guide-testing/02-refuse.sh -->
```sh
sed 's/"ephemeral": true,//' ephemeral.json > unsafe.json
if oliviadb-server --config unsafe.json 2> refused.log; then echo started; exit 1; fi
grep -o 'it needs "ephemeral": true' refused.log
```

<!-- test: guide-testing/02-refuse.out -->
```text
it needs "ephemeral": true
```

Start the server from the release archive like this in a test's setup and you have a fast server with no
Docker at all; give the test's clients the URL and the key.

**In the container modules** of the four languages the same mode is one call. It runs the image's server
with `"dir": ":memory:"` and `"ephemeral": true`, checks the server's log for the warning (an image older
than 0.5.0 does not know the mode and is refused with its log, not run silently on disk), and refuses
`restartWith` / `restart_with`, because a restart forgets everything: the restart tests of a schema's
evolution take a normal container.

| Language | Call |
| --- | --- |
| Java | `new OliviaDbContainer(image).ephemeral()` |
| Python | `OliviaDbContainer(image, ephemeral=True)` |
| JavaScript | `new OliviaDbContainer(image, { ephemeral: true })` or `.ephemeral()` before `start()` |
| Rust | `OliviaDbContainer::new(image).ephemeral()` |

## A schema's evolution

The reason for keeping ports and data across a restart: start with version 1, write data, restart
with version 2 and check that the old data reads through the new layout, and that `schema plan`
refuses what it should.

```java
db.restartWith(Path.of("ledger-v2.olv"));
assertEquals(0, db.cli("schema", "check", "/data/schema.olv").getExitCode());
```

## Fast tests, fixtures and tenants

* **Fast:** a container per test class, not per test. Starting is the cost (about two seconds);
  an operation is milliseconds. Every container module configures an ephemeral ES256 JWT issuer
  (the server's `jwt` configuration, with a key set made for the container), so each test can ask
  for a tenant of its own without a new key in the configuration and without a restart:
  `db.freshTenant("teller")` in Java, `db.fresh_tenant("teller")` in Python,
  `db.freshTenant("teller")` in JavaScript, `db.fresh_tenant("teller", &[], &["read", "memory"])`
  in Rust. The session (`test-1`, `test-2`, ...) has `http()`, `connect()` and `loadNdjson`, and
  its data is invisible to every other tenant. Attributes of the principal that the schema's row
  predicates read go with the call (`attrs`); names that no `withKey` gave are declared with
  `withJwtAttrClaims` (`jwt_attr_claims`, `jwtClaims`) before the container starts.
* **Fixtures:** seed through the typed client or via NDJSON fixtures (`db.loadNdjson` and
  `OliviaDbFixtures.loadNdjson` in Java, `db.load_ndjson` and `oliviadb.testing.load_ndjson` in
  Python, `db.loadNdjson` and `loadNdjson` of `@olivia-db/client/testing`, `db.load_ndjson` and
  `oliviadb::testing::load_ndjson` in Rust, `Session::load_ndjson` of the in-process mode), so the
  seed goes through the schema's checks and access profile grants like production data. The
  loaders of the container modules send the lines through `POST /v1/txn` in transactions of 16
  operations by default (give another size to match a profile's `txn scope cross max N`).
* **In process, in Rust: `oliviadb-embedded`.** `Embedded::open(schema_text)` starts what the
  server starts for a schema (the store on a temporary directory, removed when the value is
  dropped and never synced; the schema's profiles as the access rules; the native aggregates) and
  calls the server's handlers directly: the answers, refusals (grants, masks, the codec's 422s) and
  versions are the HTTP routes' own, with no socket and no container. It is for tests of a Rust
  service against its own schema, published to crates.io as `oliviadb-embedded` with the crates it
  is built from (the DL/I engine among them is `oliviadb-engine-dli`; `oliviadb-dli` on crates.io is the DL/I client). It is the supported Rust entry point; the crates it is built from are internal,
  carry no stability guarantee and are pinned to its exact version. It links the server's handlers, so the first build of a test binary compiles the
  server.

  ```toml
  [dev-dependencies]
  oliviadb-embedded = "0.5"
  ```

  <!-- test: testing-embedded/ledger.olv -->
  ```text
  schema ledger version 1
  aggregate Account {
    key id: string(4)
    1 balance: decimal(9,2)
    2 owner: string(20)
  }
  profile teller for service "svc" {
    txn scope cross
    get Account/{id}
    insert Account
    list Account limit 50
  }
  ```

  A fixture is one operation per line in the shape of an operation of `POST /v1/txn`
  (blank lines and `#` lines are skipped):

  <!-- test: testing-embedded/fixtures/accounts.ndjson -->
  ```text
  # two accounts of the test
  {"op":"insert","path":"Account/A1","fields":{"balance":"10.50","owner":"Ada"}}
  {"op":"insert","path":"Account/A2","fields":{"balance":"0.00","owner":"Bob"}}
  ```

  <!-- test: testing-embedded/tests/ledger.rs -->
  ```rust
  use oliviadb_embedded::Embedded;

  #[test]
  fn a_teller_reads_the_seeded_account() {
      let e = Embedded::open(include_str!("../ledger.olv")).unwrap();
      let s = e.fresh_tenant("svc");            // its own keyspace: no restart, no key per test
      assert_eq!(s.load_ndjson(include_str!("../fixtures/accounts.ndjson")).unwrap(), 2);
      let a = s.get("/v1/aggregates/Account/A1").unwrap();
      assert_eq!(a["fields"]["balance"], "10.50");
      // another test's tenant sees none of it
      assert_eq!(e.fresh_tenant("svc").get("/v1/aggregates/Account/A1").unwrap_err().status, 404);
  }
  ```

  It is applied in transactions of 16 lines, and a refused transaction is an error that names its first
  line and applies none of it. Under the default `txn scope aggregate` a batch of several roots is
  refused (403, nothing applied) and is sent again as one transaction for each run of operations on the
  same root, as the loaders of the clients do; a profile with `txn scope cross` takes the batch whole
  (the records a `txn scope cross` without `max` allows).
* **Java, Python and JavaScript have no in-process mode.** The aggregates' store lives in the
  server process, with the access profiles, the keys and the audit log, and there is no second
  implementation of them to link into other languages: a binding would put the whole server
  (its HTTP stack and its store) into each language's native library, with a native package per
  platform to build and publish for each. Use the ephemeral container, or the server binary in
  ephemeral mode, for the same effect: the same code as production, on a store that costs no
  syncs. The DL/I engine is embedded already (see [Spring Boot](spring.md)).

!!! agent "Ask your agent"
    ```text
    Using the oliviadb-develop skill, add a test class for the ledger service that starts
    OliviaDbContainer with ledger.olv and keys for teller and support (branch B1), posts an
    entry as teller, checks that support in another branch cannot read it, restarts with
    ledger-v2.olv and checks the entry is still there. Run it with OLIVIADB_IMAGE set.
    ```
