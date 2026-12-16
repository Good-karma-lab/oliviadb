// SPDX-License-Identifier: Apache-2.0
//! The server's configuration file (JSON):
//!
//! ```json
//! {"listen": "0.0.0.0:8443", "dir": "/var/lib/oliviadb",
//!  "tls": {"cert": "server.pem", "key": "server.key"},
//!  "jwt": {"issuer": "https://login.bank", "audience": "https://oliviadb.bank/api",
//!          "jwks_file": "jwks.json", "tenant_claim": "oliviadb_tenant", "default_tenant": null,
//!          "teams_claim": "groups", "attr_claims": {"branch": "branch"}},
//!  "api_keys": [{"id": "dev-2026-q4", "sha256": "<hex>", "tenant": "acme", "principal": "dev-agent",
//!                "profiles": ["read", "memory"], "teams": [], "attrs": {},
//!                "expires": "2026-12-31T00:00:00Z"}],
//!  "audit_log": "audit.jsonl",
//!  "audit_fail": "open",
//!  "schema": "bank.olv", "environment": "production", "cache_mb": 512}
//! ```
//!
//! `jwt.memory_view_teams` (optional, a list of team names): the teams an operator with the
//! `memory_audit` profile may state when viewing the memory of a principal that has no API key
//! (`crate::memory_view`); without it no team can be stated for such a principal.
//! `jwt.jwks_file` is read again on use when a second has passed since it was last read
//! (`crate::auth::JwtConfig::jwks_file`): replace it to rotate or revoke keys.
//! `jwt.jwks_url` instead (not both) fetches the issuer's key set from `https://` (`http://`
//! only to a loopback address) in the background (`crate::auth::RemoteJwks`): `jwks_refresh_s`
//! (3600; used when the response states no freshness), `jwks_min_refresh_s` (30) and
//! `jwks_max_refresh_s` (86400) bound how often it is fetched again, `jwks_max_stale_s` (86400)
//! how long the last good set serves after the last good fetch, `jwks_ca_file` adds trusted CAs.
//! `api_keys` is read again by `SIGHUP` and `POST /v1/admin/reload` (`crate::App::reload_api_keys`).
//!
//! `ephemeral` and `"dir": ":memory:"` (a server for tests): with both, and only then, the data
//! lives in a directory the server makes under the system's temporary directory when it starts
//! and removes when it ends, and no file or directory is synced (`oliviadb_core::vfs::disable_sync`).
//! Each start is an empty store, whatever the previous run wrote. `"dir": ":memory:"` without
//! `"ephemeral": true` (or `--ephemeral` on the command line), and `ephemeral` with a real `dir`
//! or with `dli` databases, are refused at start-up, so that a production configuration cannot
//! end up without durability by a slip; the server logs a warning when it starts this way.
//!
//! `cache_mb` (optional): one block cache of that many MiB for the trees of agent memory,
//! agent state and native aggregates together; without it each tree has 64 MiB of its own.
//!
//! `schema` (optional): a schema in the `.olv` language or its JSON form whose access
//! profiles are enforced on data calls (`spec/schema.md` 6), each caller under the
//! profile declared for its principal. `environment`: `production` (default) refuses
//! profiles in observe mode and gives callers without a profile no data; `staging`
//! honours observe mode and lets callers without a profile through, recording each call
//! a profile would have refused in the audit log.
//!
//! `resp_listen` (optional): the address of the Redis-protocol facade over native
//! aggregates (`crate::resp`, docs/facades.md), with the same TLS and credentials.
//!
//! `native_listen` (optional): the address of the native protocol (`crate::wire`,
//! spec/native-protocol.md; the default port is 7655), with the same TLS and credentials;
//! plain text only on a loopback address unless `native_plaintext_remote` is true (the
//! server then warns at start-up). `native_socket` (optional): a Unix socket path for it.
//! `native_limits` (optional): `{"max_frame", "max_streams", "max_connections",
//! "max_connections_per_address", "max_descriptors", "handshake_timeout_ms", "idle_timeout_ms"}`,
//! each optional (spec section 3's defaults; `max_connections_per_address` 256, 0 for none).
//!
//! `http_limits` (optional): `{"max_connections", "max_connections_per_address",
//! "handshake_timeout_ms", "header_timeout_ms", "body_timeout_ms", "idle_timeout_ms",
//! "requests_per_second_per_address", "burst_per_address", "requests_per_second_per_caller",
//! "burst_per_caller", "max_blocking", "blocking_wait_ms"}` of the HTTP listener (the two
//! blocking settings also apply to native REQUEST frames), each
//! optional, defaults in spec/server-limits.md 8 (1024 connections, 256 from one address, 0 for
//! none; 10 s for the TLS handshake and for a request's head, 60 s for its body, 60 s without a
//! request in flight; 1000 requests a second from one address with bursts of 2000, 500 of one
//! caller with bursts of 1000, 0 for none; 256 requests worked on at a time, a 5 s wait).
//!
//! `shutdown_grace_ms` (optional, default 30000): how long SIGTERM and SIGINT wait for the requests
//! in work before the process exits (`drain`: new requests get 503 `shutting-down`, retryable;
//! a request that may write is waited for without limit).
//!
//! `watch_limits` (optional): `{"max_per_principal", "max_total", "max_events", "max_targets",
//! "idle_ms"}` and `stream_limits` (optional): `{"max_total", "max_per_principal"}`, each
//! optional, defaults in spec/server-limits.md (watches 16 per principal, 1024 in all, the
//! latest 1000 events each, 64 entities or paths each, deleted after an hour unread; event
//! streams 8 per principal, 256 in all).
//!
//! `change_interval_ms` (optional, default 250): how often an open change stream (SSE, the
//! native protocol's `/v1/changes` stream) looks for new changes, 10 to 60000.
//!
//! `type_stats_interval_secs` (optional, default 300, 0 turns it off): how often the server
//! counts records and bytes per node type and index (a pass over the state tree) for
//! `/metrics`, the OpenTelemetry meter and `GET /v1/admin/stats/types`; 10 to 86400.
//!
//! `memory_query` (optional): `{"scan_rows", "timeout_ms"}`, the limits every `memory_query`
//! statement and `POST /v1/memory/query` run under: records a scan may read (default 100000,
//! 100 to 10000000) and milliseconds a statement may take (default 10000, 100 to 120000). A
//! statement over either ends with SQLSTATE 54000 or 57014. A statement of one thread
//! (`thread = '...'`) reads that thread's index, which the row limit still counts.
//!
//! `txn_limits` (optional): `{"default_records", "max_records", "max_bytes"}`, each optional
//! (spec/server-limits.md 7: 16 records for `txn scope cross` without `max`, at most 256
//! records and 4 MiB written by one transaction). `cross_txn` (optional, default true): false
//! keeps the server from starting with a service or agent profile that says `txn scope cross`.
//!
//! `mcp_data` (optional, default true): false keeps the server's data (native aggregates, DL/I
//! databases) out of MCP sessions: `POST /mcp` then offers memory and agent state only, while
//! the REST routes and the native protocol still serve the data (docs/mcp.md, "Data of the
//! server").
//!
//! `api_keys[].mcp_data` (optional, default true): false keeps the data tools out of the MCP
//! sessions of that key's principal while the server-wide `mcp_data` stays on (all keys of one
//! principal must agree). Independently, under access profiles a caller whose profile grants
//! nothing, or who has no profile, is not offered the aggregate tools.
//!
//! `proposals` (optional, default true): false switches the proposals routes off (404) and keeps
//! the proposal tools out of MCP; stored proposals stay (docs/proposals.md).
//!
//! `cdc_sinks` (optional): file sinks of the change stream (`crate::cdc`), each
//! `{"tenant": T, "principal": P, "paths": [...], "file": F, "from": "start"|"now",
//! "interval_ms": 500}`; the principal is one of `api_keys` (its profiles, attributes and
//! access profile apply), the position is kept in `F.position`.
//!
//! `sql` (optional): the SQL projection over the PostgreSQL protocol, `{"listen", "users", ...}`;
//! on while the section is there. The section is kept as it is written and read by the server
//! that serves the projection: `oliviadb-server` reads it as [`crate::sql::SqlConfig`] when it
//! starts (users with `tenant` and `principal` read data described by an OliviaDB schema, users
//! with `psb` data described by a DBD/PSB of the `dli` section; docs/sql.md), and refuses a
//! section it cannot read there.
//!
//! `dli` (optional): DL/I databases served read only over `GET /v1/dli/...` and native route
//! 0x07 (`crate::dli::DliConfig`): `{"store", "library", "databases", "runtime", "views"}`.
//! The server holds their stores exclusively while it runs.
//!
//! `public_url` (optional): the URL the HTTP API is reached at from outside (behind a
//! proxy, a load balancer or a DNS name); default the `listen` address (`http://`, or
//! `https://` with `tls`; `0.0.0.0` as `localhost`). Confirmation links (subject erasure)
//! are `<public_url>/v1/admin/confirmations/<nonce>`. MCP over HTTP also uses its origin
//! (scheme, host and port) to validate browser requests.
//!
//! `models` (optional): the built-in CPU models of the agent memory (embedder, reranker,
//! injection guard, personal-data masker), `crate::models`; without it the lexical embedder.
//!
//! API keys are stored as the hex SHA-256 of the key (`oliviadb-server --hash-key KEY`).

use crate::auth::{ApiKey, AuthConfig, JwtConfig};
use oliviadb_mcp::{Identity, Profile};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The bounds of `memory_query.scan_rows` and `memory_query.timeout_ms` (milliseconds).
pub const MEMORY_QUERY_ROWS: (u64, u64) = (100, 10_000_000);
pub const MEMORY_QUERY_TIMEOUT_MS: (u64, u64) = (100, 120_000);

/// The bounds of `change_interval_ms`, in milliseconds.
const CHANGE_INTERVAL_MS: (u64, u64) = (10, 60_000);

pub struct Config {
    pub listen: String,
    /// The URL clients and operators reach the HTTP API at (`public_url`); confirmation
    /// links are made from it.
    pub public_url: String,
    /// The Redis-protocol facade's address, when it is served.
    pub resp_listen: Option<String>,
    /// The native protocol's address and Unix socket, when served; plain text beyond
    /// loopback allowed; its limits.
    pub native_listen: Option<String>,
    pub native_socket: Option<PathBuf>,
    pub native_plaintext_remote: bool,
    pub native_limits: crate::wire::Limits,
    /// The HTTP listener's connection limits and deadlines (spec `server-limits.md` 8).
    pub http_limits: crate::limits::HttpLimits,
    /// How long a shutdown (SIGTERM, SIGINT) waits for the requests in work before it ends the
    /// ones that only read (`shutdown_grace_ms`, default 30 000; `drain`).
    pub shutdown_grace: std::time::Duration,
    /// Watches and event streams of the HTTP API (spec `server-limits.md`).
    pub watch_limits: oliviadb_mcp::WatchLimits,
    pub stream_limits: crate::StreamLimits,
    /// Transactions (spec `server-limits.md` 7) and the kill switch of `txn scope cross`.
    pub txn_limits: crate::TxnLimits,
    pub cross_txn: bool,
    /// How often per-type statistics are sampled (`type_stats_interval_secs`); zero is off.
    pub type_stats_interval: std::time::Duration,
    /// How often open change streams look for new changes (`change_interval_ms`).
    pub change_interval: std::time::Duration,
    /// The server's data offered to MCP sessions (`mcp_data`, default true).
    pub mcp_data: bool,
    /// Principals whose API keys say `"mcp_data": false` (no data tools in their MCP sessions).
    pub mcp_data_off: Vec<(String, String)>,
    /// The proposals routes and tools (`proposals`, default true).
    pub proposals: bool,
    /// The limits of `memory_query` (`memory_query`).
    pub memory_query: oliviadb_sql::exec::Limits,
    pub dir: PathBuf,
    /// `"ephemeral": true`: see [`Config::check_ephemeral`].
    pub ephemeral: bool,
    pub tls: Option<(PathBuf, PathBuf)>,
    pub auth: AuthConfig,
    pub audit_log: Option<PathBuf>,
    /// `audit_fail`: `"open"` (default) or `"closed"`: refuse requests while the audit log cannot be written.
    pub audit_fail_closed: bool,
    /// The schema whose profiles are enforced, and whether this is a staging server.
    pub schema: Option<PathBuf>,
    pub staging: bool,
    /// File sinks of the change stream, with their poll interval.
    pub cdc_sinks: Vec<(crate::cdc::FileSink, std::time::Duration)>,
    /// One block cache for the trees, in bytes (`cache_mb`).
    pub cache_bytes: Option<usize>,
    /// `recall_index_mb`: the agent memory's recall index budget (spec memory-index.md);
    /// `None`: the memory's default (256 MiB).
    pub recall_index_bytes: Option<usize>,
    /// Where the backup goes that is made before a directory of an earlier version is raised
    /// to this version's format (`upgrade_backup`; default beside `dir`, docs/upgrade-0.5.md).
    pub upgrade_backup: Option<PathBuf>,
    /// `upgrade_without_backup`: raise it without a backup (dangerous: no way back).
    pub upgrade_without_backup: bool,
    /// DL/I databases served read only.
    pub dli: Option<crate::dli::DliConfig>,
    /// The `sql` section as written (the SQL projection; read by the server that serves it,
    /// [`crate::sql::SqlConfig::from_json`] for `oliviadb-server`).
    pub sql: Option<Value>,
    /// The built-in models of the agent memory (`models`; `crate::models`).
    pub models: Option<crate::models::ModelsConfig>,
}

/// The `api_keys` of a configuration: each key's SHA-256, identity and optional `id` and
/// `expires`; ids are unique (they name keys in the audit log and the metrics).
pub fn parse_api_keys(v: &Value) -> Result<Vec<ApiKey>, String> {
    let mut api_keys = vec![];
    for k in v.as_array().cloned().unwrap_or_default() {
        if let (Some(t), Some(p)) = (k["tenant"].as_str(), k["principal"].as_str()) {
            crate::auth::check_identity(t, p).map_err(|e| format!("api_keys[]: {e}"))?;
        }
        api_keys.push(ApiKey {
            id: k["id"].as_str().map(String::from),
            expires_ms: match &k["expires"] {
                Value::Null => None,
                e => Some(
                    oliviadb_schema::codec::parse_timestamp(e.as_str().ok_or("api_keys[].expires: an RFC 3339 timestamp")?)
                        .map_err(|m| format!("api_keys[].expires: {m}"))?
                        / 1000,
                ),
            },
            sha256: hex32(k["sha256"].as_str().ok_or("api_keys[].sha256 missing")?)?,
            identity: Identity {
                tenant: k["tenant"].as_str().ok_or("api_keys[].tenant missing")?.into(),
                principal: k["principal"].as_str().ok_or("api_keys[].principal missing")?.into(),
                teams: strs(&k["teams"]),
                profiles: strs(&k["profiles"]).iter().map(|p| profile(p)).collect::<Result<_, _>>()?,
            },
            attrs: map(&k["attrs"]).into_iter().map(|(a, b)| (a.to_ascii_lowercase(), b)).collect(),
        });
    }
    // Key ids name keys in the audit log: one id, one key.
    let mut ids = std::collections::HashSet::new();
    for k in &api_keys {
        if let Some(i) = &k.id
            && !ids.insert(i.clone())
        {
            return Err(format!("api_keys: id {i:?} is given to two keys"));
        }
    }
    Ok(api_keys)
}

/// The API keys of the configuration file at `path`, for a reload without a restart
/// ([`crate::App::reload_api_keys`]); nothing else of the file is read.
pub fn load_api_keys(path: &Path) -> Result<Vec<ApiKey>, String> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    parse_api_keys(&v["api_keys"])
}

impl Config {
    /// The access profiles of the configured schema, if any.
    pub fn access_profiles(&self) -> Result<Option<crate::AccessProfiles>, String> {
        let Some(p) = &self.schema else { return Ok(None) };
        load_profiles(p, self.staging)?.with_txn(self.txn_limits.clone(), self.cross_txn).map(Some)
    }
}

/// The access profiles of a schema file (`.olv` text or its JSON form).
pub fn load_profiles(p: &Path, staging: bool) -> Result<crate::AccessProfiles, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    let sc = oliviadb_schema::load(&text).map_err(|d| oliviadb_schema::report(&p.display().to_string(), &d))?;
    crate::AccessProfiles::new(sc, staging)
}

fn profile(s: &str) -> Result<Profile, String> {
    match s {
        "read" => Ok(Profile::Read),
        "memory" => Ok(Profile::Memory),
        "admin" => Ok(Profile::Admin),
        "memory_audit" => Ok(Profile::MemoryAudit),
        o => Err(format!("unknown profile {o}")),
    }
}

fn hex32(s: &str) -> Result<[u8; 32], String> {
    if s.len() != 64 {
        return Err("sha256 must be 64 hexadecimal digits".into());
    }
    let mut o = [0u8; 32];
    for (i, b) in o.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| "sha256 is not hexadecimal".to_string())?;
    }
    Ok(o)
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn map(v: &Value) -> std::collections::HashMap<String, String> {
    v.as_object().map(|o| o.iter().filter_map(|(k, x)| x.as_str().map(|s| (k.clone(), s.to_string()))).collect()).unwrap_or_default()
}

impl Config {
    /// Read a configuration file; relative paths in it are relative to its directory.
    pub fn load(path: &Path) -> Result<Config, String> {
        let base = path.parent().unwrap_or(Path::new("."));
        let rel = |p: &str| -> PathBuf { if Path::new(p).is_absolute() { PathBuf::from(p) } else { base.join(p) } };
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let s = |k: &str| v[k].as_str().map(String::from);
        let tls = match &v["tls"] {
            Value::Object(t) => Some((
                rel(t.get("cert").and_then(|x| x.as_str()).ok_or("tls.cert missing")?),
                rel(t.get("key").and_then(|x| x.as_str()).ok_or("tls.key missing")?),
            )),
            _ => None,
        };
        let jwt = match &v["jwt"] {
            Value::Object(_) => {
                let j = &v["jwt"];
                let attr_claims = match j.get("attr_claims") {
                    None => Default::default(),
                    Some(v) if v.as_object().is_some_and(|o| o.values().all(Value::is_string)) => map(v),
                    Some(_) => return Err("jwt.attr_claims: expected an object mapping claim names to attribute names (strings)".into()),
                };
                let secs = |k: &str, default: u64| -> Result<std::time::Duration, String> {
                    match &j[k] {
                        Value::Null => Ok(std::time::Duration::from_secs(default)),
                        n => n.as_u64().filter(|&n| n >= 1).map(std::time::Duration::from_secs).ok_or(format!("jwt.{k}: a number of seconds from 1")),
                    }
                };
                let (jwks_file, jwks, jwks_remote) = match (j["jwks_file"].as_str(), j["jwks_url"].as_str()) {
                    (Some(_), Some(_)) => return Err("jwt: give jwks_file or jwks_url, not both".into()),
                    (None, None) => return Err("jwt.jwks_file or jwt.jwks_url missing".into()),
                    (Some(f), None) => {
                        let jwks_file = rel(f);
                        let jwks: Value = serde_json::from_str(&std::fs::read_to_string(&jwks_file).map_err(|e| format!("{}: {e}", jwks_file.display()))?)
                            .map_err(|e| format!("{}: {e}", jwks_file.display()))?;
                        (Some(jwks_file), jwks, None)
                    }
                    (None, Some(u)) => {
                        crate::models_external::check_fetch_url(u).map_err(|e| format!("jwt.jwks_url {e}"))?;
                        let (refresh, min, max, stale) = (
                            secs("jwks_refresh_s", 3600)?,
                            secs("jwks_min_refresh_s", 30)?,
                            secs("jwks_max_refresh_s", 86400)?,
                            secs("jwks_max_stale_s", 86400)?,
                        );
                        if min > max {
                            return Err("jwt: jwks_min_refresh_s is more than jwks_max_refresh_s".into());
                        }
                        let ca = j["jwks_ca_file"].as_str().map(&rel);
                        (None, Value::Null, Some(Arc::new(crate::auth::RemoteJwks::new(u.to_string(), ca, refresh, min, max, stale))))
                    }
                };
                Some(JwtConfig {
                    issuer: j["issuer"].as_str().ok_or("jwt.issuer missing")?.into(),
                    audience: j["audience"].as_str().ok_or("jwt.audience missing")?.into(),
                    jwks,
                    tenant_claim: j["tenant_claim"].as_str().unwrap_or("oliviadb_tenant").into(),
                    default_tenant: j["default_tenant"].as_str().map(String::from),
                    teams_claim: j["teams_claim"].as_str().unwrap_or("groups").into(),
                    attr_claims,
                    jwks_file,
                    jwks_cache: Default::default(),
                    jwks_remote,
                    view_teams: j["memory_view_teams"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                })
            }
            _ => None,
        };
        let api_keys = parse_api_keys(&v["api_keys"])?;
        let mut cdc_sinks = vec![];
        for s in v["cdc_sinks"].as_array().cloned().unwrap_or_default() {
            let (t, p) = (s["tenant"].as_str().unwrap_or(""), s["principal"].as_str().unwrap_or(""));
            let k = api_keys
                .iter()
                .find(|k: &&ApiKey| k.identity.tenant == t && k.identity.principal == p)
                .ok_or_else(|| format!("cdc_sinks: no api key for tenant {t:?} principal {p:?}"))?;
            let caller = crate::auth::Caller { identity: k.identity.clone(), user: None, attrs: k.attrs.clone(), method: "sink", key_id: None };
            let file = rel(s["file"].as_str().ok_or("cdc_sinks[].file missing")?);
            let from = s["from"].as_str().unwrap_or("start");
            if from != "start" && from != "now" {
                return Err(format!("cdc_sinks[].from {from:?}: start or now"));
            }
            let interval = std::time::Duration::from_millis(s["interval_ms"].as_u64().unwrap_or(500).max(10));
            cdc_sinks.push((crate::cdc::FileSink::new(caller, strs(&s["paths"]), file, from), interval));
        }
        let cache_bytes = match &v["cache_mb"] {
            Value::Null => None,
            c => Some(c.as_u64().filter(|&m| (1..=1 << 20).contains(&m)).ok_or("cache_mb: a number of MiB from 1")? as usize * (1 << 20)),
        };
        let recall_index_bytes = match &v["recall_index_mb"] {
            Value::Null => None,
            c => Some(c.as_u64().filter(|&m| (1..=1 << 20).contains(&m)).ok_or("recall_index_mb: a number of MiB from 1")? as usize * (1 << 20)),
        };
        let upgrade_without_backup = match &v["upgrade_without_backup"] {
            Value::Null => false,
            Value::Bool(b) => *b,
            _ => return Err("upgrade_without_backup: true or false".into()),
        };
        if upgrade_without_backup && !v["upgrade_backup"].is_null() {
            return Err("upgrade_backup and upgrade_without_backup exclude each other".into());
        }
        let mut native_limits = crate::wire::Limits::default();
        if let Some(l) = v.get("native_limits").filter(|l| !l.is_null()) {
            let n = |k: &str| -> Result<Option<u64>, String> {
                match &l[k] {
                    Value::Null => Ok(None),
                    x => x.as_u64().filter(|&n| n > 0).map(Some).ok_or_else(|| format!("native_limits.{k}: a positive number")),
                }
            };
            if let Some(x) = n("max_frame")? {
                native_limits.max_frame = u32::try_from(x).ok().filter(|&f| f >= 4096).ok_or("native_limits.max_frame: 4096 to 4294967295")?;
            }
            if let Some(x) = n("max_streams")? {
                native_limits.max_streams = x as usize;
            }
            if let Some(x) = n("max_connections")? {
                native_limits.max_connections = x as usize;
            }
            match &l["max_connections_per_address"] {
                Value::Null => {}
                x => {
                    native_limits.max_connections_per_address =
                        x.as_u64().ok_or("native_limits.max_connections_per_address: a number, 0 for no limit")? as usize
                }
            }
            if let Some(x) = n("max_descriptors")? {
                native_limits.max_descriptors = x as usize;
            }
            if let Some(x) = n("handshake_timeout_ms")? {
                native_limits.handshake_timeout = std::time::Duration::from_millis(x);
            }
            if let Some(x) = n("idle_timeout_ms")? {
                native_limits.idle_timeout = std::time::Duration::from_millis(x);
            }
        }
        let pos = |o: &Value, sect: &str, k: &str| -> Result<Option<u64>, String> {
            match &o[k] {
                Value::Null => Ok(None),
                x => x.as_u64().filter(|&n| n > 0).map(Some).ok_or_else(|| format!("{sect}.{k}: a positive number")),
            }
        };
        let mut http_limits = crate::limits::HttpLimits::default();
        if let Some(l) = v.get("http_limits").filter(|l| !l.is_null()) {
            let ms = |k: &str| -> Result<Option<std::time::Duration>, String> { Ok(pos(l, "http_limits", k)?.map(std::time::Duration::from_millis)) };
            if let Some(x) = pos(l, "http_limits", "max_connections")? {
                http_limits.max_connections = x as usize;
            }
            match &l["max_connections_per_address"] {
                Value::Null => {}
                x => http_limits.max_connections_per_address = x.as_u64().ok_or("http_limits.max_connections_per_address: a number, 0 for no limit")? as usize,
            }
            if let Some(d) = ms("handshake_timeout_ms")? {
                http_limits.handshake_timeout = d;
            }
            if let Some(d) = ms("header_timeout_ms")? {
                http_limits.header_timeout = d;
            }
            if let Some(d) = ms("body_timeout_ms")? {
                http_limits.body_timeout = d;
            }
            if let Some(d) = ms("idle_timeout_ms")? {
                http_limits.idle_timeout = d;
            }
            // Rates: 0 switches a limit off.
            let num = |k: &str| -> Result<Option<u32>, String> {
                match &l[k] {
                    Value::Null => Ok(None),
                    x => x
                        .as_u64()
                        .filter(|n| *n <= u32::MAX as u64)
                        .map(|n| Some(n as u32))
                        .ok_or_else(|| format!("http_limits.{k}: a whole number, 0 for no limit")),
                }
            };
            if let Some(x) = num("requests_per_second_per_address")? {
                http_limits.rate_per_address.per_second = x;
            }
            if let Some(x) = num("burst_per_address")? {
                http_limits.rate_per_address.burst = x;
            }
            if let Some(x) = num("requests_per_second_per_caller")? {
                http_limits.rate_per_caller.per_second = x;
            }
            if let Some(x) = num("burst_per_caller")? {
                http_limits.rate_per_caller.burst = x;
            }
            if let Some(x) = pos(l, "http_limits", "max_blocking")? {
                http_limits.max_blocking = x as usize;
            }
            if let Some(d) = ms("blocking_wait_ms")? {
                http_limits.blocking_wait = d;
            }
        }
        let mut watch_limits = oliviadb_mcp::WatchLimits::default();
        if let Some(l) = v.get("watch_limits").filter(|l| !l.is_null()) {
            if let Some(x) = pos(l, "watch_limits", "max_per_principal")? {
                watch_limits.max_per_principal = x as usize;
            }
            if let Some(x) = pos(l, "watch_limits", "max_total")? {
                watch_limits.max_total = x as usize;
            }
            if let Some(x) = pos(l, "watch_limits", "max_events")? {
                watch_limits.max_events = x as usize;
            }
            if let Some(x) = pos(l, "watch_limits", "max_targets")? {
                watch_limits.max_targets = x as usize;
            }
            if let Some(x) = pos(l, "watch_limits", "idle_ms")? {
                watch_limits.idle = std::time::Duration::from_millis(x);
            }
        }
        let mut stream_limits = crate::StreamLimits::default();
        if let Some(l) = v.get("stream_limits").filter(|l| !l.is_null()) {
            if let Some(x) = pos(l, "stream_limits", "max_total")? {
                stream_limits.max_total = x as usize;
            }
            if let Some(x) = pos(l, "stream_limits", "max_per_principal")? {
                stream_limits.max_per_principal = x as usize;
            }
        }
        let mut txn_limits = crate::TxnLimits::default();
        if let Some(l) = v.get("txn_limits").filter(|l| !l.is_null()) {
            if let Some(x) = pos(l, "txn_limits", "default_records")? {
                txn_limits.default_records = u32::try_from(x).map_err(|_| "txn_limits.default_records: too large".to_string())?;
            }
            if let Some(x) = pos(l, "txn_limits", "max_records")? {
                txn_limits.max_records = u32::try_from(x).map_err(|_| "txn_limits.max_records: too large".to_string())?;
            }
            if let Some(x) = pos(l, "txn_limits", "max_bytes")? {
                txn_limits.max_bytes = x as usize;
            }
            if txn_limits.default_records > txn_limits.max_records {
                return Err(format!("txn_limits: default_records ({}) is over max_records ({})", txn_limits.default_records, txn_limits.max_records));
            }
        }
        let change_interval = match &v["change_interval_ms"] {
            Value::Null => std::time::Duration::from_millis(250),
            x => std::time::Duration::from_millis(
                x.as_u64()
                    .filter(|n| (CHANGE_INTERVAL_MS.0..=CHANGE_INTERVAL_MS.1).contains(n))
                    .ok_or_else(|| format!("change_interval_ms: a whole number of milliseconds, {} to {}", CHANGE_INTERVAL_MS.0, CHANGE_INTERVAL_MS.1))?,
            ),
        };
        let type_stats_interval = match &v["type_stats_interval_secs"] {
            Value::Null => std::time::Duration::from_secs(300),
            x => std::time::Duration::from_secs(
                x.as_u64()
                    .filter(|n| *n == 0 || (10..=86_400).contains(n))
                    .ok_or("type_stats_interval_secs: 0 (off) or a whole number of seconds, 10 to 86400")?,
            ),
        };
        let memory_query = {
            let m = &v["memory_query"];
            if let Value::Object(o) = m
                && let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "scan_rows" | "timeout_ms"))
            {
                return Err(format!("memory_query.{k}: unknown (scan_rows, timeout_ms)"));
            } else if !matches!(m, Value::Object(_) | Value::Null) {
                return Err("memory_query: an object {scan_rows, timeout_ms}".into());
            }
            let bounded = |name: &str, default: u64, (lo, hi): (u64, u64)| match &m[name] {
                Value::Null => Ok(default),
                x => x.as_u64().filter(|n| (lo..=hi).contains(n)).ok_or_else(|| format!("memory_query.{name}: a whole number from {lo} to {hi}")),
            };
            oliviadb_sql::exec::Limits {
                scan_rows: Some(bounded("scan_rows", oliviadb_sql::memsql::DEFAULT_SCAN_ROWS, MEMORY_QUERY_ROWS)?),
                timeout_ms: Some(bounded("timeout_ms", oliviadb_sql::memsql::DEFAULT_TIMEOUT_MS, MEMORY_QUERY_TIMEOUT_MS)?),
            }
        };
        let cross_txn = match &v["cross_txn"] {
            Value::Null => true,
            Value::Bool(b) => *b,
            _ => return Err("cross_txn: true or false".into()),
        };
        let mcp_data = match &v["mcp_data"] {
            Value::Null => true,
            Value::Bool(b) => *b,
            _ => return Err("mcp_data: true or false".into()),
        };
        // A key's `mcp_data: false` keeps the data tools out of its MCP sessions. Keys of one
        // principal share its sessions' tool list, so they must agree.
        let mut mcp_data_off: Vec<(String, String)> = vec![];
        {
            let mut seen: std::collections::HashMap<(String, String), bool> = Default::default();
            for k in v["api_keys"].as_array().cloned().unwrap_or_default() {
                let on = match &k["mcp_data"] {
                    Value::Null => true,
                    Value::Bool(b) => *b,
                    _ => return Err("api_keys[].mcp_data: true or false".into()),
                };
                let who = (k["tenant"].as_str().unwrap_or("").to_string(), k["principal"].as_str().unwrap_or("").to_string());
                if seen.insert(who.clone(), on).is_some_and(|p| p != on) {
                    return Err(format!("api_keys: the keys of principal {:?} (tenant {:?}) disagree on mcp_data", who.1, who.0));
                }
                if !on && !mcp_data_off.contains(&who) {
                    mcp_data_off.push(who);
                }
            }
        }
        let proposals = match &v["proposals"] {
            Value::Null => true,
            Value::Bool(b) => *b,
            _ => return Err("proposals: true or false".into()),
        };
        let dli = match &v["dli"] {
            Value::Null => None,
            d => Some(crate::dli::DliConfig::from_json(d, &|p| rel(p))?),
        };
        let sql = match &v["sql"] {
            Value::Null => None,
            q @ Value::Object(_) => Some(q.clone()),
            _ => return Err("sql: an object is required".into()),
        };
        let c = Config {
            models: crate::models::ModelsConfig::parse(&v["models"], base)?,
            dli,
            sql,
            native_listen: s("native_listen"),
            native_socket: s("native_socket").map(|p| rel(&p)),
            native_plaintext_remote: v["native_plaintext_remote"].as_bool().unwrap_or(false),
            native_limits,
            http_limits,
            shutdown_grace: std::time::Duration::from_millis(match &v["shutdown_grace_ms"] {
                Value::Null => 30_000,
                x => x.as_u64().ok_or("shutdown_grace_ms: a number of milliseconds")?,
            }),
            watch_limits,
            stream_limits,
            txn_limits,
            cross_txn,
            change_interval,
            type_stats_interval,
            mcp_data,
            mcp_data_off,
            proposals,
            memory_query,
            cache_bytes,
            recall_index_bytes,
            upgrade_backup: s("upgrade_backup").map(|p| rel(&p)),
            upgrade_without_backup,
            cdc_sinks,
            public_url: match s("public_url") {
                Some(u) if u.starts_with("https://") || u.starts_with("http://") => u.trim_end_matches('/').to_string(),
                Some(u) => return Err(format!("public_url {u:?}: an http:// or https:// URL")),
                None => default_public_url(&s("listen").unwrap_or_else(|| "127.0.0.1:8080".into()), tls.is_some()),
            },
            listen: s("listen").unwrap_or_else(|| "127.0.0.1:8080".into()),
            resp_listen: s("resp_listen"),
            dir: match s("dir").ok_or("dir missing")? {
                d if d == MEMORY_DIR => PathBuf::from(MEMORY_DIR),
                d => rel(&d),
            },
            ephemeral: match &v["ephemeral"] {
                Value::Null => false,
                Value::Bool(b) => *b,
                _ => return Err("ephemeral: true or false".into()),
            },
            tls,
            auth: AuthConfig { jwt, api_keys },
            audit_log: s("audit_log").map(|p| rel(&p)),
            audit_fail_closed: match s("audit_fail").as_deref() {
                None | Some("open") => false,
                Some("closed") => true,
                Some(o) => return Err(format!("audit_fail {o:?}: open or closed")),
            },
            schema: s("schema").map(|p| rel(&p)),
            staging: match s("environment").as_deref() {
                None | Some("production") => false,
                Some("staging") => true,
                Some(o) => return Err(format!("environment {o:?}: production or staging")),
            },
        };
        refuse_unix_only(&c, cfg!(unix))?;
        Ok(c)
    }
}

/// The `dir` that asks for an ephemeral store (see `ephemeral`).
pub const MEMORY_DIR: &str = ":memory:";

impl Config {
    /// The rules of the ephemeral mode, which the server applies before it opens anything:
    /// `flag` is `--ephemeral` of the command line. `Ok(true)`: run on a temporary store, no
    /// syncs. The mode needs both the explicit switch and `"dir": ":memory:"`, so neither a
    /// configuration copied from a test into production nor a real directory with the switch
    /// left on can lose data silently.
    pub fn check_ephemeral(&mut self, flag: bool) -> Result<bool, String> {
        let on = self.ephemeral || flag;
        let memory = self.dir == Path::new(MEMORY_DIR);
        if memory && !on {
            return Err("dir \":memory:\" is an ephemeral store, thrown away when the server ends, with no syncs: it needs \"ephemeral\": true in the configuration (or --ephemeral); production data needs a real dir".into());
        }
        if on && !memory {
            return Err(format!("ephemeral is for \"dir\": \":memory:\" only, not {}: it would turn syncs off for data meant to stay", self.dir.display()));
        }
        if on && self.dli.is_some() {
            return Err("ephemeral cannot be combined with dli: the DL/I databases are data sets that stay".into());
        }
        self.ephemeral = on;
        Ok(on)
    }
}

/// The HTTP API's URL when `public_url` is not configured: the listen address with the
/// scheme TLS gives, an unspecified host (`0.0.0.0`, `[::]`) as `localhost`.
fn default_public_url(listen: &str, tls: bool) -> String {
    let scheme = if tls { "https" } else { "http" };
    let (host, port) = listen.rsplit_once(':').unwrap_or((listen, ""));
    let host = if host == "0.0.0.0" || host == "[::]" || host.is_empty() { "localhost" } else { host };
    if port.is_empty() { format!("{scheme}://{host}") } else { format!("{scheme}://{host}:{port}") }
}

/// Settings that need Unix sockets (`native_socket`, `dli.programs.unix`): refused where
/// there are none (`unix` false: Windows), so a configuration never asks for a listener that
/// silently is not there.
fn refuse_unix_only(c: &Config, unix: bool) -> Result<(), String> {
    if unix {
        return Ok(());
    }
    let mut set = vec![];
    if c.native_socket.is_some() {
        set.push("native_socket");
    }
    if c.dli.as_ref().and_then(|d| d.programs.as_ref()).is_some_and(|p| p.unix.is_some()) {
        set.push("dli.programs.unix");
    }
    if set.is_empty() {
        return Ok(());
    }
    Err(format!("{}: Unix sockets, which this platform does not have; use native_listen (TCP) instead", set.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_only_settings_are_refused_without_unix() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-unix-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        std::fs::write(&p, r#"{"dir": "x", "native_socket": "n.sock"}"#).unwrap();
        #[cfg(unix)]
        {
            let c = Config::load(&p).unwrap();
            assert_eq!(refuse_unix_only(&c, true), Ok(()));
            let e = refuse_unix_only(&c, false).unwrap_err();
            assert!(e.starts_with("native_socket: Unix sockets"), "{e}");
        }
        // Without Unix, loading the configuration is the refusal.
        #[cfg(not(unix))]
        {
            let Err(e) = Config::load(&p) else { panic!("loaded") };
            assert!(e.starts_with("native_socket: Unix sockets"), "{e}");
        }
        std::fs::write(&p, r#"{"dir": "x"}"#).unwrap();
        assert_eq!(refuse_unix_only(&Config::load(&p).unwrap(), false), Ok(()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn ephemeral_needs_the_switch_and_the_memory_dir() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-ephemeral-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |text: &str| {
            std::fs::write(&p, text).unwrap();
            Config::load(&p).unwrap()
        };
        // :memory: alone is refused, the flag or the setting allows it.
        let mut c = load(r#"{"dir": ":memory:"}"#);
        assert_eq!(c.dir, Path::new(":memory:"), "not made relative to the configuration");
        let e = c.check_ephemeral(false).unwrap_err();
        assert!(e.contains("needs \"ephemeral\": true"), "{e}");
        assert_eq!(c.check_ephemeral(true), Ok(true));
        assert_eq!(load(r#"{"dir": ":memory:", "ephemeral": true}"#).check_ephemeral(false), Ok(true));
        // The switch with a real directory is refused too.
        let e = load(r#"{"dir": "x", "ephemeral": true}"#).check_ephemeral(false).unwrap_err();
        assert!(e.contains("\":memory:\" only"), "{e}");
        assert!(load(r#"{"dir": "x"}"#).check_ephemeral(true).is_err());
        // An ordinary configuration is not ephemeral.
        assert_eq!(load(r#"{"dir": "x"}"#).check_ephemeral(false), Ok(false));
        std::fs::write(&p, r#"{"dir": ":memory:", "ephemeral": "yes"}"#).unwrap();
        assert!(Config::load(&p).err().unwrap().starts_with("ephemeral:"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn upgrade_backup_settings() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-upgrade-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| (c.upgrade_backup, c.upgrade_without_backup))
        };
        assert_eq!(load("").unwrap(), (None, false));
        assert_eq!(load(r#", "upgrade_without_backup": true"#).unwrap(), (None, true));
        assert_eq!(load(r#", "upgrade_backup": "/b/pre""#).unwrap(), (Some("/b/pre".into()), false));
        assert!(load(r#", "upgrade_without_backup": "yes""#).unwrap_err().contains("true or false"));
        assert!(load(r#", "upgrade_backup": "/b", "upgrade_without_backup": true"#).unwrap_err().contains("exclude each other"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cache_mb() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-cache-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| c.cache_bytes)
        };
        assert_eq!(load(""), Ok(None));
        assert_eq!(load(r#", "cache_mb": 512"#), Ok(Some(512 << 20)));
        assert!(load(r#", "cache_mb": 0"#).is_err());
        assert!(load(r#", "cache_mb": "big""#).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `txn_limits` and `cross_txn` (spec/server-limits.md 7): defaults 16, 256, 4 MiB and
    /// on; positive integers only; the default bound not over the maximum.
    #[test]
    fn txn_limits() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-txn-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| (c.txn_limits, c.cross_txn))
        };
        let dflt = crate::TxnLimits { default_records: 16, max_records: 256, max_bytes: 4_194_304 };
        assert_eq!(load(""), Ok((dflt.clone(), true)));
        assert_eq!(
            load(r#", "txn_limits": {"default_records": 4, "max_records": 8, "max_bytes": 1024}, "cross_txn": false"#),
            Ok((crate::TxnLimits { default_records: 4, max_records: 8, max_bytes: 1024 }, false))
        );
        assert_eq!(load(r#", "txn_limits": {"max_bytes": 0}"#), Err("txn_limits.max_bytes: a positive number".into()));
        assert_eq!(load(r#", "txn_limits": {"default_records": 9, "max_records": 8}"#), Err("txn_limits: default_records (9) is over max_records (8)".into()));
        assert_eq!(load(r#", "cross_txn": "no""#), Err("cross_txn: true or false".into()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `memory_query`: the built-in limits unless set, each inside its documented bounds.
    #[test]
    fn memory_query_limits() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-memq-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| (c.memory_query.scan_rows, c.memory_query.timeout_ms))
        };
        assert_eq!(load(""), Ok((Some(100_000), Some(10_000))));
        assert_eq!(load(r#", "memory_query": {"scan_rows": 5000000}"#), Ok((Some(5_000_000), Some(10_000))));
        assert_eq!(load(r#", "memory_query": {"scan_rows": 100, "timeout_ms": 120000}"#), Ok((Some(100), Some(120_000))));
        assert_eq!(load(r#", "memory_query": {"scan_rows": 99}"#), Err("memory_query.scan_rows: a whole number from 100 to 10000000".into()));
        assert_eq!(load(r#", "memory_query": {"scan_rows": 10000001}"#), Err("memory_query.scan_rows: a whole number from 100 to 10000000".into()));
        assert_eq!(load(r#", "memory_query": {"timeout_ms": 99}"#), Err("memory_query.timeout_ms: a whole number from 100 to 120000".into()));
        assert_eq!(load(r#", "memory_query": {"timeout_ms": "10s"}"#), Err("memory_query.timeout_ms: a whole number from 100 to 120000".into()));
        assert_eq!(load(r#", "memory_query": {"rows": 1}"#), Err("memory_query.rows: unknown (scan_rows, timeout_ms)".into()));
        assert_eq!(load(r#", "memory_query": 5"#), Err("memory_query: an object {scan_rows, timeout_ms}".into()));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `change_interval_ms`: 250 ms unless set; whole milliseconds from 10 to 60000.
    #[test]
    fn change_interval() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-interval-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| c.change_interval.as_millis())
        };
        assert_eq!(load(""), Ok(250));
        assert_eq!(load(r#", "change_interval_ms": 10"#), Ok(10));
        assert_eq!(load(r#", "change_interval_ms": 60000"#), Ok(60000));
        let bad = Err("change_interval_ms: a whole number of milliseconds, 10 to 60000".to_string());
        for v in ["9", "0", "60001", "-5", "2.5", "\"fast\"", "true"] {
            assert_eq!(load(&format!(r#", "change_interval_ms": {v}"#)), bad, "{v}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `api_keys[].mcp_data`: false keeps the data tools out of that principal's MCP sessions;
    /// keys of one principal must agree.
    #[test]
    fn mcp_data_per_key() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-mcp-key-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let h = "00".repeat(32);
        let load = |keys: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x", "api_keys": [{keys}]}}"#)).unwrap();
            Config::load(&p).map(|c| c.mcp_data_off)
        };
        let key =
            |id: &str, p: &str, extra: &str| format!(r#"{{"id": "{id}", "sha256": "{h}", "tenant": "t", "principal": "{p}", "profiles": ["read"]{extra}}}"#);
        assert_eq!(load(&key("a", "agent", "")), Ok(vec![]));
        assert_eq!(load(&format!("{}, {}", key("a", "agent", r#", "mcp_data": false"#), key("b", "app", ""))), Ok(vec![("t".into(), "agent".into())]));
        assert_eq!(load(&key("a", "agent", r#", "mcp_data": "no""#)), Err("api_keys[].mcp_data: true or false".into()));
        assert!(load(&format!("{}, {}", key("a", "agent", r#", "mcp_data": false"#), key("b", "agent", ""))).unwrap_err().contains("disagree on mcp_data"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `mcp_data`: on unless false; nothing but a boolean.
    #[test]
    fn mcp_data() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-mcp-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| c.mcp_data)
        };
        assert_eq!(load(""), Ok(true));
        assert_eq!(load(r#", "mcp_data": false"#), Ok(false));
        assert_eq!(load(r#", "mcp_data": "off""#), Err("mcp_data: true or false".into()));
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| c.proposals)
        };
        assert_eq!((load(""), load(r#", "proposals": false"#)), (Ok(true), Ok(false)));
        assert_eq!(load(r#", "proposals": 0"#), Err("proposals: true or false".into()));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn public_url() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-url-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| c.public_url)
        };
        assert_eq!(load(""), Ok("http://127.0.0.1:8080".into()));
        assert_eq!(load(r#", "listen": "0.0.0.0:8443""#), Ok("http://localhost:8443".into()));
        assert_eq!(load(r#", "public_url": "https://db.example.com/""#), Ok("https://db.example.com".into()));
        assert!(load(r#", "public_url": "db.example.com""#).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The `sql` section is read by the server that serves the projection: a user naming a PSB
    /// (data described by a DBD/PSB) reads its agent PSB relative to the configuration; one
    /// naming both a PSB and a tenant is refused.
    #[test]
    fn sql_section_read_by_its_server() {
        let d = std::env::temp_dir().join(format!("oliviadb-config-sql-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("c.json");
        let load = |extra: &str| {
            std::fs::write(&p, format!(r#"{{"dir": "x"{extra}}}"#)).unwrap();
            Config::load(&p).map(|c| c.sql)
        };
        let psb = r#"{"listen": "127.0.0.1:5432", "users": [{"name": "teller", "password": "plain:demo", "psb": "psb/teller.psb"}]}"#;
        let got = load(&format!(r#", "sql": {psb}"#)).unwrap().unwrap();
        assert_eq!(got["users"][0]["psb"], "psb/teller.psb");
        let e = crate::sql::SqlConfig::from_json_at(&got, &d).err().unwrap();
        assert!(e.contains("teller.psb"), "{e}");
        std::fs::create_dir_all(d.join("psb")).unwrap();
        std::fs::write(
            d.join("psb/teller.psb"),
            "         PCB   TYPE=DB,DBDNAME=ACCTDB,PROCOPT=G,KEYLEN=6\n         SENSEG NAME=ACCT,PARENT=0\n         PSBGEN LANG=COBOL,PSBNAME=TELLER\n         END\n",
        )
        .unwrap();
        let q = crate::sql::SqlConfig::from_json_at(&got, &d).unwrap();
        assert!(q.users.is_empty());
        assert_eq!(q.dli_users["teller"].psb.psb.pcbs[0].dbd, "ACCTDB");
        let both = serde_json::json!({"listen": "x", "users": [{"name": "t", "password": "plain:x", "psb": "psb/teller.psb", "tenant": "a"}]});
        assert!(crate::sql::SqlConfig::from_json_at(&both, &d).err().unwrap().contains("not both"));
        assert_eq!(load(""), Ok(None));
        assert_eq!(load(r#", "sql": "on""#), Err("sql: an object is required".into()));
        let _ = std::fs::remove_dir_all(&d);
    }
}
