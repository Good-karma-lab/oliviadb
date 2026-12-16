# Changelog

Notable changes to the specifications, in the format of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Format versions are in the
documents themselves; `COMPATIBILITY.md` maps them to releases.

## [Unreleased]

## [0.5.5] - 2026-12-16

### Added

- `COMPATIBILITY.md`: the rule for C ABI 20 (`oliviadb_replace_records`, `oliviadb_export_records`). Refs OliviaDB/oliviadb#366

## [0.5.4] - 2026-12-16

Not published as a whole: the core release, the engine crates, Maven Central and PyPI were not built (the macOS release runners were unavailable). Everything listed here ships in 0.5.5.

### Fixed

- `server-limits.md` 8: the default request rates are 10000 a second per caller and 20000 per client address (500 and 1000 held every HTTP benchmark to about 500 requests a second), and a 429 carries `retry-after-ms` and `retry_after_ms` with the exact wait. Refs OliviaDB/oliviadb#319.
- `native-protocol.md` 6.2: a CHANGE frame of an erased data subject carries the node's path, type and key after `parent` (it has no node to show them), so that a client can decode it and a consumer resumes past an erasure. Refs OliviaDB/oliviadb#308.
- OpenAPI: `POST /v1/txn` has typed operations (`TxnOp`, one schema per `op`, discriminated by `op`) and results (`TxnResult`: `op`, `path`, `deleted`, `values`, `value`); versions are decimal strings; a schema with two types is a `oneOf` (generators refuse the array form); the `{path}` of `/v1/aggregates/{path}` may be sent percent-encoded as one value, as generated clients do. Refs OliviaDB/oliviadb#313.
- `native-protocol.md` 4.5 and the OpenAPI: an index lookup in count mode takes `limit` as visible hits (entries the caller may see), `scanned` equals `count`, a `next` that follows an entry the caller was not shown is opaque or sealed, and a lookup on an index over a masked, excluded or not-`get`-granted field is refused with 403. Refs OliviaDB/oliviadb#302.
- OpenAPI: `memory_feedback` says feedback is per principal and an item is credited once per principal per hour; `swarm_claim` says the claims namespace is written only by the swarm tools. Refs OliviaDB/oliviadb#302, OliviaDB/oliviadb#285.
- `COMPATIBILITY.md`: C ABI 19 for 0.5.0, 0.5.1 and 0.5.2 (the rows said 16), with rules for ABI 18 and 19. Refs OliviaDB/oliviadb#303.
- `sdk-dsl.md`: the Java builder refuses an unset required field and fills no default (#248); the generated forms are the ones the code generates (Java `Children<Account>`, the TypeScript node path `CustomerPath`, the bound value of an `add` in each language, `BankDb`); Python `with db.txn()` runs once. Refs OliviaDB/oliviadb#262, OliviaDB/oliviadb#264.
- `schema.md` 4.5: a regrouped database is unloaded and reloaded with `oliviadb extract` and `oliviadb load` (there is no `oliviadb ims export` or `import`). Refs OliviaDB/oliviadb#290.
- `schema/examples/bank.olv`: the keyed child `Txn` is declared `duplicate` (its twins are the example's intent: the core's codegen tests read them), which the warning for a keyed child with neither `unique` nor `duplicate` asked for. Refs OliviaDB/oliviadb#247.

## [0.5.2] - 2026-12-15

No specification change; the compatibility row names the 0.5.2 releases.

## [0.5.1] - 2026-12-15

### Fixed

- `server-limits.md` 8: the default request rates are 10000 a second per caller and 20000 per client address (500 and 1000 held every HTTP benchmark to about 500 requests a second), and a 429 carries `retry-after-ms` and `retry_after_ms` with the exact wait. Refs OliviaDB/oliviadb#319.
- `native-protocol.md` 6.2: a CHANGE frame of an erased data subject carries the node's path, type and key after `parent` (it has no node to show them), so that a client can decode it and a consumer resumes past an erasure. Refs OliviaDB/oliviadb#308.
- OpenAPI: `POST /v1/txn` has typed operations (`TxnOp`, one schema per `op`, discriminated by `op`) and results (`TxnResult`: `op`, `path`, `deleted`, `values`, `value`); versions are decimal strings; a schema with two types is a `oneOf` (generators refuse the array form); the `{path}` of `/v1/aggregates/{path}` may be sent percent-encoded as one value, as generated clients do. Refs OliviaDB/oliviadb#313.
- OpenAPI: the "erase a data subject" summary no longer says that every copy becomes unreadable: the key is destroyed, so the store and later backups cannot be decrypted, while an earlier backup of the keys still holds it. Refs OliviaDB/oliviadb#227
- OpenAPI: the 200 answer of `GET /v1/aggregates/{path}` accepts the `count` and `aggregate` answers
  (`{count, scanned, next, version[, aggregate]}`), and `NativeNode` has the `next` map of a cut tree. Refs OliviaDB/oliviadb#230.
- `native-protocol.md`: a tree read is cut at 1000 nodes below the requested node (the node itself is not
  counted), not 1000 nodes in all. Refs OliviaDB/oliviadb#231.

## [0.5.0] - 2026-12-14

### Breaking

- `native-protocol.md` 6, `sdk-dsl.md` 3, and the network API: a tree read of more than 1000 nodes is cut, not
  refused with 422. The answer holds up to 1000 nodes and names each cut listing in `next` (HTTP) or `cuts`
  (native), with an empty string when not yet started (`after` empty is no `after`); typed clients expose the
  cut listing as a `Page` with its `next` and the tree's `cuts`. Migration: follow `next`/`cuts` instead of
  expecting 422; the 0.5.0 SDKs do. Refs OliviaDB/oliviadb#15.
- Erasure of a native data subject (`POST /v1/admin/aggregates/erase`, native route `0x0C`) needs a second
  admin's confirmation: the first call answers 202 with `request_state`, and the call is repeated with it to
  erase. Migration: send the returned `request_state` after another admin confirms (valid 15 minutes, single
  use); update clients and runbooks.
- `schema.md` 6.2: a cascade (`on delete cascade`) deletes only into nodes the profile could delete itself, else
  403 and nothing is deleted. Migration: grant `delete` on the child types. Refs OliviaDB/oliviadb#127.
- `schema.md` 6.3: a positional twin of a proposal is pinned as its ordinal at submission, and `unchanged` and
  `check` refuse positional `@n` with 422. Migration: name the twin by its ordinal. Refs OliviaDB/oliviadb#122,
  #123.

### Added

- Aggregates of a field over a bounded listing (`native-protocol.md` 4.7, `sdk-dsl.md` 4,
  `oliviadb-api.openapi.json`, `GET /v1/aggregates/{path}`, MCP `aggregate_read`): `aggregate=sum:F|min:F|max:F`
  over the `limit` examined nodes, exact, `null` for no value, 422 on overflow, 403 for a field the profile
  masks or leaves out; typed `sum`, `min`, and `max` moved out of Open in `sdk-dsl.md`. Refs
  OliviaDB/oliviadb#114.
- `PUT /v1/aggregates/{path}` (OpenAPI `aggregate_put`) and native `WRITE` `method` `PUT` (`native-protocol.md`,
  `sdk-dsl.md` 3): whole-node upsert (200 updated, 201 inserted, answer with `path`, `op`, and `version`) and
  typed `put(coll, New{..})` generation rules. Refs OliviaDB/oliviadb#115.
- Optional fields (`schema.md` 3, 4.1, 4.5, 4.5.1, 7; `native-protocol.md` 5, 7; `sdk-dsl.md` 2): `optional` on
  a field, `null`/`NULL`/maybe values across readers, patch clearing with `null`, presence bytes and new layout
  id only for types with optional fields, trailing native descriptor `presence` section, `schema plan` rules
  (required-to-optional allowed; optional-to-required refused unless a `backfill` clause is given, which every
  reader shows for versions holding no value), and no `NULL` in DL/I-described layouts. Refs
  OliviaDB/oliviadb#148.
- `native-protocol.md` 4.5 and 4.6, `sdk-dsl.md` 3: index ranges (`from`, `to`, `prefix`, `after`, `next`) on
  `LOOKUP`, `where` filters over a listing page (`limit` examined nodes, `next`), and `count=true` on listings
  and index ranges. Refs OliviaDB/oliviadb#114.
- `native-protocol.md` 4.4 and network API: `POST /v1/aggregates:batchGet`, native route `0x12 BATCH_GET`, and
  MCP tool `aggregate_batch_get` (up to 100 nodes, or 10 with `tree`, in one snapshot with per-path status,
  grants, rows, and masks). Refs OliviaDB/oliviadb#116.
- `dli-programs.md` 3.7 and 3.8: negotiated ordered DL/I database-call groups (frames `0x41`/`0x42`, C ABI 17
  `oliviadb_call_group`), groups closed by a commit point (`dli_call_group=2`, `DLI_CALL_GROUP_SYNC` /
  `DLI_GROUP_SYNC_RESULT`, C ABI 18), and independent reads over distinct database PCBs (`dli_call_reads=1`,
  `DLI_CALL_READS` / `DLI_READS_RESULT`, C ABI 19).
- `operational-utilities.md` and `unload-format.md`: database-wide point-in-time recovery, online reorganization
  (`ADMIN_REORG 0x13`), per-type statistics, bulk export/load (`ADMIN_BULK 0x14`) including `kind=dli` (with
  optional `sync=false` leaving the log sync to a later batch, `durable: false` in the reply), and the
  `ims-unload` format.
- `server-limits.md` 11: model request `budget_ms`, 408 retries, lasting refusals as 502 `model-refused`, and
  model health. Refs OliviaDB/oliviadb#163.
- Cross-language conformance cases `conformance/value-text.json` for the four SDKs. Refs OliviaDB/oliviadb#150.
- Native frames: back-pressure for blocking requests and completion deadlines.
- `sdk-dsl.md` 1: `/v1/data/catalog` answers schema name, version, and each node type's current layout id.
- Swarm task claims: MCP tools `swarm_claim`, `swarm_heartbeat`, and `swarm_release`
  (`oliviadb-api.openapi.json`), native route `0x11 SWARM` (`POST /v1/swarm/{claim|heartbeat|release}`), and team
  scope in agent state (`visibility` `team` by default or `tenant`).
- `schema.md` 4.10 and `schema/oliviadb-schema.schema.json`: storage groups. `group <name>` on a node type stores that
  type and its descendants apart from the clustered layout (at most 9 groups besides `primary` per aggregate), an
  imported DBD gives the same through its `DATASET` statements, and the layout is kept in the catalog. A storage
  choice only: key order, positions, parentage, twin order, locks and statuses are those of the clustered layout.
  Refs OliviaDB/oliviadb#204.
- `dli-programs.md` 3.6: call patterns (`dli_pattern`, `programs.pattern_bytes`): the client sends the shape of the
  `GU`, `GN` and `GNP` calls a program repeats after a `DLI_CALL_AHEAD`, and the server runs the steps after it in
  one answer, a run not past the most calls seen in it. Refs OliviaDB/oliviadb#200.

### Changed

- `dli-programs.md` 3.6: read-ahead after `GU` (unqualified `GNP`s under the found segment, up to 1024 calls, was
  64, and bounded by `programs.record_prefetch_bytes`), a read-ahead window kept per PCB that grows while its results
  are used and shrinks when they are not, hold-walk (`GHN`/`GHNP`) read-ahead, and read-ahead carried across a
  `REPL` call. Refs OliviaDB/oliviadb#198, #199.
- `storage-format.md`: tables of 4 KiB blocks or more are written page-aligned with filters after their blocks.
- `server-limits.md` 5 and 10: issuer key sets by URL (`jwt.jwks_url`), `api_keys` reload by `SIGHUP` and
  `POST /v1/admin/reload`, key/JWKS metrics, and audit line fields (`protocol`, `mcp`, SQL login/statement lines,
  `key` on 401; Refs OliviaDB/oliviadb#168).
- `memory-index.md` Erasure and `oliviadb-api.openapi.json`: erase answer `state_items_deleted` and `not_reached`,
  subject export `agent_state`, 404 for unknown subject (Refs OliviaDB/oliviadb#161, #169); `memory_search`
  documented as word search (BM25), plus `memory_recall` `min_score` and `memory_query` descriptions (Refs
  OliviaDB/oliviadb#96, #97).
- MCP tool `memory_erase_subject` (`oliviadb-api.openapi.json`): optional `request_state` and `confirm` arguments
  so clients on MCP revisions 2025-06-18 and 2025-11-25 confirm via `structuredContent`
  `{status: "confirmation_required", request_state, confirm_with}`.
- `native-protocol.md` 4: a committed `TXN` or `WRITE` whose reply exceeds `max_frame` answers 200 with
  `results_omitted: true` instead of ERROR 413. Refs OliviaDB/oliviadb#171.
- `sdk-dsl.md` 2: TypeScript node reads return `[]` for child collections.
- Vector search: adaptive breadth without `ef_search`, and `complete: false` when a filter leaves too few
  candidates in a large tenant.

### Fixed

- `server-limits.md` 8: the default request rates are 10000 a second per caller and 20000 per client address (500 and 1000 held every HTTP benchmark to about 500 requests a second), and a 429 carries `retry-after-ms` and `retry_after_ms` with the exact wait. Refs OliviaDB/oliviadb#319.
- `native-protocol.md` 6.2: a CHANGE frame of an erased data subject carries the node's path, type and key after `parent` (it has no node to show them), so that a client can decode it and a consumer resumes past an erasure. Refs OliviaDB/oliviadb#308.
- OpenAPI: `POST /v1/txn` has typed operations (`TxnOp`, one schema per `op`, discriminated by `op`) and results (`TxnResult`: `op`, `path`, `deleted`, `values`, `value`); versions are decimal strings; a schema with two types is a `oneOf` (generators refuse the array form); the `{path}` of `/v1/aggregates/{path}` may be sent percent-encoded as one value, as generated clients do. Refs OliviaDB/oliviadb#313.
- `native-protocol.md`: `ROWS` head lists every flag bit and the order of its fields (async state, tokens, cuts).
  Refs OliviaDB/oliviadb#84.
- `path-keys.md`: a new twin whose ordinal would exceed 1,024 bytes is refused. Refs OliviaDB/oliviadb#126.
- `schema.md`: enum members must have distinct stored values (Refs OliviaDB/oliviadb#124); an enum widening read
  by older generated code is a `SchemaMismatch` only for a node holding a new member (Refs OliviaDB/oliviadb#85).

### Security

- Proposals: masked fields are always listed as changed, approvers see record keys only where their profile
  grants `get`, and changes the approver cannot see are counted.
- Vector search: readiness wait holds no slot, `min_version` above committed version is refused, and concurrent
  searches per caller are capped.

## [0.4.0] - 2026-12-10

### Breaking

- `sdk-dsl.md`: the Java runtime interface is number 2. Generated Java models end with a
  `Path path` component, and code generated for interface 1 is refused when it loads:
  regenerate it with the `oliviadb` of this release.
- `sdk-dsl.md` 3 and 4: a watch is on the transport's typed class only: `HttpDb.watch(..).send()`
  (a batch) and `NativeDb.watch(..).stream()` (the change stream); Java no longer has `Db.watch`.
- `memory-index.md`: `memory_consolidate` refuses `cool_after_days` (episodes are not cooled).

### Added

- `sdk-dsl.md` 1 to 5: Java descriptors (`ModelType.of(..)`, `FieldType`), the node's path on
  every model, `<Schema>HttpDb` and `<Schema>NativeDb`, `NativeTransport` and `NativePool`.
- `native-protocol.md` 6: routes `0x0A` to `0x0F` for layouts and operator reports.
- Vector search over native aggregates: the schema declaration `index NAME vector on
  Aggregate/Type(fields) [using MODEL]` (`schema.md`, JSON Schema `schema/oliviadb-schema.schema.json`,
  example `schema/examples/vector.olv`), the native route `0x09 VECTOR_SEARCH`
  (`native-protocol.md` 4.1), the limits of `server-limits.md` 12, and `POST /v1/vector-search/{index}`
  in `oliviadb-api.openapi.json`.

### Changed
- MCP tools: `oliviadb_path` is `memory_browse` and `watch_create` is `memory_watch` (the REST
  `operationId`s follow; the old names stay deprecated aliases for one release). New tools
  `memory_watch_delete`, `memory_watch_list`, `memory_episode_retract`, `memory_list_facts`,
  `memory_list_episodes` and `memory_export` with routes `/v1/memory/episodes/retract`,
  `/v1/memory/facts/list`, `/v1/memory/episodes/list`, `/v1/memory/export`; new parameters
  `min_score` and `only_matches` (`memory_recall`, `state_search`), `expires_ms`
  (`memory_watch`); `version` in write results and recall facts (generated document
  `oliviadb-api.openapi.json`).
- The MCP tools' input schemas describe every parameter and `memory_recall` and `state_update`
  declare `alternatives` and `create_parents` (generated document `oliviadb-api.openapi.json`).

### Added

- `server-limits.md` 2: `change_interval_ms`, how often open change streams look for new
  changes (default 250, 10 to 60000).
- `schema.md` 6: `mask T.f partial(n, fixed)`, the last n characters after a fixed `***` (the
  value's length is not shown); JSON form `{"how": "partial", "keep": n, "fixed": true}`, in the
  JSON Schema too.
- `native-protocol.md` 6: the last frame of a tree read with `each` carries `cuts` (flag bit 5),
  the listings it cut and their `next`, as the HTTP answer's `next` member does.
- Network API `POST /v1/txn`: `check` with `where`, a precondition on field values (a value, or
  one of `eq`, `ne`, `gt`, `ge`, `lt`, `le` per field); 412 `precondition-failed` with the
  members `path`, `field`, `op`, `expected` only when a value differs. `sdk-dsl.md` 3:
  `t.check`.
- Network API `POST /v1/txn`: `"as"` on an `update` with `add` names the new value of an added
  field, `$name` as a path segment of a later operation uses it as a key, and the answer of the
  update holds the new `values` (a server-assigned sequence for child keys without a read).
  `sdk-dsl.md` 3: bound values in `txn`.
- Problem documents carry `index`, `existing`, `grant`, `limit`, `field` and `target` as
  extension members (RFC 9457, section 3.2): `sdk-dsl.md` 3, `native-protocol.md` 8, the
  openapi `Problem`.
- Attributes with several values (`memory-index.md`, "Valid time and transaction time"): the
  cardinality `many`, declared per attribute with `POST /v1/memory/attributes` (MCP tool
  `memory_attribute`; generated document `oliviadb-api.openapi.json`).
- `memory-retrieval.md` (draft): what `memory_search`, `memory_read` and `memory_query` answer,
  what the caller sees, and the guarantee that the memory log is the source (a stored episode
  is never replaced by a summary; a rejected fact never loses its episode).
- `oliviadb-api.openapi.json`: `POST /v1/memory/search`, `/v1/memory/read`, `/v1/memory/query`.
- Proposals (`schema.md` 6.3): what `propose` grants mean (submit, inspect under the viewer's
  profile, approve as one transaction against the base version, reject, withdraw, expiry,
  stale, erasure, audit), the profile statement `approve proposals of`, its JSON Schema member
  `approves`, the routes `/v1/proposals`, the native protocol route `0x08 PROPOSAL`.

### Changed

- `memory-retrieval.md` section 2 and `oliviadb-api.openapi.json`: the `visibility` of `memory_remember`
  and `memory_assert` is `private`, `tenant` or `team:<name>` (a team of the writer); other values
  are refused, not stored as private.
- `memory-index.md`: episodes are no longer cooled (their text replaced by a summary);
  consolidation never changes an episode. `memory_consolidate` no longer takes
  `cool_after_days`.

## [0.3.0] - 2026-12-09

### Changed

- The OliviaDB core is now licensed under Apache-2.0, like these specifications. No interface changes.

## [0.2.3] - 2026-12-07

Version alignment with OliviaDB 0.2.3. No specification or interface changes.

## [0.2.2] - 2026-12-06

Version alignment with OliviaDB 0.2.2. No specification or interface changes.

## [0.2.1] - 2026-12-06

Version alignment with OliviaDB 0.2.1. No specification or interface changes.

## [0.2.0] - 2026-12-06

### Added
- DL/I programs through a server (`dli-programs.md` 3.6): GN and GNP read-ahead. HELLO's
  `dli_read_ahead` asks for it and READY says the most calls the server runs ahead;
  `DLI_CALL_AHEAD` 0x3B answered with `DLI_RESULTS` 0x3C (the call's result and the results
  run ahead of it), `DLI_SETTLE` 0x3D says how many were given to the program. A record read
  ahead beyond the program's position is taken back, never waited for: the client's control
  connection (`DLI_WATCH` 0x3E) receives `DLI_TAKE_BACK` 0x3F and answers how many results it
  gave.
- Layouts (`schema.md` 4.2): a registration's source may carry its text (the copybook, the
  class, the schema declaration); the registry keeps it once under its SHA-256 (`L/x/`), the
  source names it by digest; identity and numbers do not change.
- DL/I programs (`dli-programs.md` 2.2, 3.5): C ABI version 16, `oliviadb_call_layout`, a
  call site's layout with its copybook text, in process and in client mode (frames
  `DLI_LAYOUT` 0x39 and `DLI_LAYOUT_NUMBER` 0x3A); the writes of the next call record it.
- Network API (`oliviadb-api.openapi.json`): `GET /v1/admin/layouts` and
  `/v1/admin/layouts/{id}`, the layout registries read only, with source texts.
- DL/I programs through a server (`dli-programs.md` 4): `randomizers` in the `dli` section,
  the installation's HDAM and PHDAM randomizing modules (module name or `*` to a shared
  library, or `OLVHASH1`); a database whose module is registered neither way is refused.
- Server limits (`server-limits.md` 9) and the network API (`oliviadb-api.openapi.json`):
  `state_list`, `state_namespaces` and `state_search` answer with `next`, a cursor sealed
  for the tenant, the principal and the request, passed back as `after` to read the next
  page; it reads all of a namespace, a prefix or a search past the furthest `offset`
  (10,000), each item that stays in place exactly once while others write. A cursor that
  does not open for the caller and request is refused with 422.
- Models behind a network service (`server-limits.md` 11, `memory-index.md` "Vector entry"):
  an embedder of the OpenAI embeddings API and a reranker of the Cohere rerank API, with
  timeouts, retries, batches and a cap on requests at a time; their model ids
  (`<provider>:<model>[+masked]`) and dimensions in the recall index's marker, so that a
  change of model needs `memory-index reindex`; a failing model answers 503, retryable.
- Agent memory, valid time and transaction time (`memory-index.md`, "Valid time and
  transaction time"): a claim holds until the next claim's `valid_from` in its attribute's
  timeline; a fact told late about the past closes only the claim that held then and never
  replaces the current one; `known_at` answers from the claims recorded by then, with the
  validity they had then, and hides every record written later.
- Subject erasure's confirmation (`memory-index.md`, "Erasure"; network API
  `GET`/`POST /v1/admin/confirmations/{nonce}`): the link is the answering server's own
  route (`public_url`), confirmed by another principal with the admin profile.
- Transactions across records (`schema.md` 6.2): a transaction is all or none and
  serialisable over any records of the database its profile may write; `txn scope cross` is
  allowed for services, for agents through `propose` only, with `max N records` and
  `on (A, B)` (language, IR `txn_max_records` and `txn_on`, JSON Schema); the server's
  `txn_limits` (16 records by default, at most 256, 4 MiB written; 413 `txn-too-large`), the
  `cross_txn` kill switch, the audit entry of a several-record transaction and the
  transaction metrics (`server-limits.md` 7). The example `bank.olv` has a `payments`
  profile; the SDK examples transfer between two customers in one transaction.
- Server limits (`server-limits.md`): watches (at most 64 entities or paths, 16 per principal,
  1024 per server, the latest 1000 events, deleted after an hour unread; `first` in a watch's
  answer is the position of its oldest kept event), event streams (8 per principal, 256 per
  server; one more is 429), the SQL projection (`max_connections` 100 with SQLSTATE 53300, an
  authentication deadline of 60 s, messages before authentication at most 10,000 bytes), the
  local DL/I socket (private modes, peer credential check), the JWKS file read again after a
  second, `/metrics` for the admin profile.
- Network API (`oliviadb-api.openapi.json`): 429 on creating a watch and on opening an event
  stream; `first` in the answer of `GET /v1/watches/{id}`, and 404 for a watch that is gone.

### Changed
- Storage format: a reader takes the log and the manifest record by record, and a record
  whose length runs past the end of its file is not a record; a table's footer and index
  locations are checked (without overflow) to lie inside the file, else the table is corrupt;
  `CURRENT` over 4 KiB is corrupt.
- Network API (`oliviadb-api.openapi.json`): `memory_remember` and `memory_assert` without
  `visibility` are private to the caller (before: the tenant's); a client that relied on every
  principal of a tenant seeing its facts passes `"visibility": "tenant"`.
- C ABI versions 15 (`oliviadb_register_olvhash1`, a module's order chosen by the host; a
  database whose `RMNAME=` module is registered neither way is refused) and 16
  (`oliviadb_call_layout`), see `COMPATIBILITY.md`.

### Security
- Server limits (`server-limits.md` 2): open event streams are woken by one notifier per
  server when something they report may have changed, not each on its own timer.
- Server limits (`server-limits.md` 8): request rates per client address (1000 a second,
  bursts of 2000) and per caller (500, bursts of 1000), past them 429 `rate-limited` with
  `Retry-After`; at most 256 requests worked on at a time, a request waiting more than 5 s for
  a place answered 503 `busy`.
- Models behind a network service (`server-limits.md` 11): the key only from an environment
  variable, never logged or returned, never sent over plain `http` to another host without
  `insecure_http`; `send_masked` masks personal data before text leaves the server.
- Network API (`oliviadb-api.openapi.json`): `memory_remember` is idempotent per step of the
  calling principal and private to it unless `visibility` is `tenant`; `memory_retract` is
  for the fact's author, or an admin that can see the fact (anyone else: as a missing fact);
  agent state's tenant items are changed and deleted by the principal that created them, or,
  created with `shared`, changed by others with `expected_version` (403 otherwise).
- API keys (`server-limits.md` 10): `id` (named in the audit log) and `expires` (refused with
  401 from then on) per entry of `api_keys`.
- Server limits (`server-limits.md` 9): context packs (24 hours, the newest 256 per principal,
  16,384 per server) and agent state pages (`limit` 1 to 1000, `offset` at most 10,000, search
  vectors of at most 4096 components; 422 beyond).
- Network API (`oliviadb-api.openapi.json`): `memory_assert` takes `visibility` and is private
  to the caller unless it is `tenant`.
- Server limits (`server-limits.md` 8): connections and deadlines of the listeners. The HTTP
  listener's `http_limits` (1 024 connections, 256 per client address, TLS handshake 10 s,
  request head 10 s, body 60 s with 408 `request-timeout`, 60 s without a request in flight),
  and `max_connections_per_address` (256) of the native protocol (`native-protocol.md` 3).

## [0.1.3] - 2026-12-04

No changes to the documents; released in lockstep with the Java client fix (an insert of a
node with a composite key sent the key parts out of their declared order).

### Changed
- `COMPATIBILITY.md`: the 0.1.3 row.

## [0.1.2] - 2026-12-04

### Added
- Typed models and queries in the SDKs (`sdk-dsl.md`, draft): `oliviadb codegen`, per-type
  models, keys, paths and patches, the operations and what each sends, the type mapping of the
  four languages.
- Typed code reads nodes written under another layout of their type by field number
  (`sdk-dsl.md` 1): the writer layout's fields from the native protocol's descriptor or from
  the new route `GET /v1/layouts/{id}` (`oliviadb-api.openapi.json`); `SchemaMismatch` only
  for a field whose type conflicts, naming it and both types.

### Changed
- `COMPATIBILITY.md`: the 0.1.2 row; typed code generated by a core release runs on the SDK
  runtimes of the same release or later.

## [0.1.1] - 2026-12-04

### Added
- DL/I programs through a server (`dli-programs.md`, draft): program isolation and deadlock
  outcomes as IMS documents them (BC, U0777; U3310 for an optional lock wait limit), units of
  work committed at commit points, the client mode of `liboliviadb_dli` (C ABI 14, additive),
  and the native protocol's DL/I frames (`0x30`-`0x38`, with the library members and the
  outcome of a commit point whose answer was lost).

### Changed
- `COMPATIBILITY.md`: a row per release; 0.1.0 had C ABI 13, 0.1.1 has 14.

## [0.1.0] - 2026-12-03

### Added
- DL/I databases over the network API, read only: `GET /v1/dli/{path}` (`DBD/SEG/key/...`, a
  segment, its subtree in hierarchic sequence with `tree=true`, or a listing) and native route
  `0x07 DLI` (`native-protocol.md` 6.4): answers in the form of aggregate answers, fields typed
  by the DBD's TYPE= and re-encoded into schema-language layouts on the wire, under the
  caller's PSB sensitivity, ROWS predicates and masks.
- Store lock (`storage-format.md`, "Store lock"): one opener per tree across processes, an
  advisory lock on `LOCK` holding the holder's process id; a second opener fails at once naming
  it; the operating system releases the lock when the holder ends.
- Native protocol: what a TLS client does (section 1): offers ALPN `oliviadb/1` and refuses
  another or none, verifies the chain (platform roots or a CA file) and the server name.
- Storage format: units of work across trees (`storage-format.md`, "Units of work across trees"):
  the marker and decision records, the undo list, the commit steps and recovery at open.
- Network API: `POST /v1/admin/memory/index/purge` (`memory_index_purge`) and `purge` on
  `POST /v1/admin/subjects/erase`: the recall index's purge after an erasure (`memory-index.md`).
- Agent memory's recall index on disk, format 1 (draft, `memory-index.md`): index entries in
  the record's tree and commit, term tokens under the tenant key, vectors sealed like the
  record's text, a memory budget, erasure and an explicit, resumable upgrade.
- Path keys format 2 (typed keys) is final (version 1): key length bounds, mandatory parts,
  the collations of version 1, fixed decimal scale; the draft's open list settled.
- Native protocol and row format, version 1 (draft, `native-protocol.md`): multiplexed
  frames over TCP, TLS or a Unix socket; reads answered with stored key and value bytes and
  per-connection type descriptors; requests mapped one to one to the HTTP routes.
- Native protocol: `string(n)` fields travel without their trailing pad blanks (section 6.3);
  decoders restore the layout bytes exactly, hidden and masked strings as zeros; P13 for a
  value that does not restore.
- Network API: `each` on a tree read (`GET /v1/aggregates/{path}?tree=true&each=N`): at most
  N children in each listing of the subtree, the first in key order, so a whole aggregate
  with the newest children of each kind is one request.
- Network API: relative updates, `"add"` in an update (`POST /v1/txn`, `PATCH /v1/aggregates/...`).
