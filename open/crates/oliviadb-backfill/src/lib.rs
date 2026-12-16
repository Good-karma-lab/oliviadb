// SPDX-License-Identifier: Apache-2.0
//! Internal crate of OliviaDB; no stability guarantee. Use `oliviadb-embedded` (Rust) or a client library.
//!
//! `oliviadb migrate`, the crate oliviadb-backfill: data steps for "add a field with a new number and copy the values"
//! (`docs/migrations.md`). The runner walks a type page by page and copies a field into
//! another with a guarded transaction (`check` on the old value, then `update`), so a writer that
//! changes the old field meanwhile is never overwritten: the check fails with 412, the node
//! is read again and the new value is copied. What ran is kept in the database itself, in agent
//! state under the namespace `migrations`: one document per step with its status, counts and
//! the path of the last node done, so a run that was killed goes on from there, and a step that
//! finished is not run again.
//!
//! The runner speaks the network API through [`Api`]: [`http::HttpApi`] over HTTP(S), or any
//! implementation in a test.

pub mod http;
pub mod ndjson;

use oliviadb_core::sha256;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// An answer that is not a success: the HTTP status and the problem document.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub body: Value,
    /// Optional server-requested delay from a `Retry-After` response header.
    pub retry_after: Option<Duration>,
}

impl ApiError {
    pub fn new(status: u16, detail: impl Into<String>) -> ApiError {
        ApiError { status, body: json!({"status": status, "detail": detail.into()}), retry_after: None }
    }
    pub fn detail(&self) -> String {
        self.body["detail"].as_str().unwrap_or("").to_string()
    }
    /// A refusal that sending the request again may cure.
    pub fn retryable(&self) -> bool {
        matches!(self.status, 429 | 502 | 503 | 504) || self.body["retryable"].as_bool().unwrap_or(false) && self.status != 412
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.status, self.detail())
    }
}

/// The network API as the runner uses it: a request (method, path with its query, an optional
/// JSON body) and the status and JSON of the answer.
pub trait Api {
    fn call(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ApiError>;

    /// Another handle on the same server for a worker thread (its own connections), or `None`
    /// when the API cannot be shared: then `Options::concurrency` above 1 is refused.
    fn fork(&self) -> Option<Box<dyn Api + Send>> {
        None
    }
}

/// `for Customer/Account set balance_v2 = balance [where balance_v2 = default]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub name: String,
    pub hash: String,
    /// The types from the aggregate down to the one whose nodes are copied.
    pub types: Vec<String>,
    pub to: String,
    pub from: String,
    pub only_default: bool,
}

/// Reads a step: one `for ... set ...` statement; blank lines and `#` or `//` comments are ignored.
pub fn parse_step(name: &str, text: &str) -> Result<Step, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.starts_with("//")).collect();
    let [line] = lines.as_slice() else {
        return Err(format!("{name}: one statement expected (for TYPE set NEW = OLD [where NEW = default]), found {}", lines.len()));
    };
    let w: Vec<&str> = line.split_whitespace().collect();
    let bad = || format!("{name}: expected `for TYPE set NEW = OLD [where NEW = default]`, found {line:?}");
    if w.len() < 6 || w[0] != "for" || w[2] != "set" || w[4] != "=" {
        return Err(bad());
    }
    let types: Vec<String> = w[1].split('/').map(String::from).collect();
    if types.iter().any(|t| t.is_empty() || t == "*" || t.contains('{')) {
        return Err(format!("{name}: the type path is Aggregate[/Child...] (for Customer/Account), found {:?}", w[1]));
    }
    let only_default = match &w[6..] {
        [] => false,
        ["where", f, "=", "default"] if *f == w[3] => true,
        _ => return Err(format!("{name}: the only condition is `where {} = default` (the new field holds no value yet)", w[3])),
    };
    Ok(Step { name: name.to_string(), hash: sha256::hex(&sha256::digest(line.as_bytes())), types, to: w[3].to_string(), from: w[5].to_string(), only_default })
}

/// The steps of a directory: files `*.step`, in the order of their names.
pub fn read_steps(dir: &Path) -> Result<Vec<Step>, String> {
    let mut names: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "step"))
        .collect();
    names.sort();
    names
        .iter()
        .map(|p| {
            let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
            parse_step(p.file_stem().and_then(|s| s.to_str()).unwrap_or(""), &text)
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct Options {
    /// Nodes examined per page of the listing (1 to 1000).
    pub page: usize,
    /// Whether `page` was asked for (`--page`): when not, a listing that the profile limits to fewer
    /// nodes per call is read with that many (#263).
    pub page_explicit: bool,
    pub dry_run: bool,
    /// Tries of a request that was answered 429/503 or not at all, and the first wait (doubled).
    pub retries: u32,
    pub backoff: Duration,
    /// Tries of one node whose old value changed under the copy.
    pub contention: u32,
    /// Nodes of a page copied at the same time (1: one after the other). Every copy is its own
    /// guarded transaction, and a page is finished before its position is recorded, so the
    /// record keeps meaning "every node up to this one is done".
    pub concurrency: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { page: 100, page_explicit: false, dry_run: false, retries: 6, backoff: Duration::from_millis(200), contention: 8, concurrency: 1 }
    }
}

/// What a step did (of this run: a resumed step counts from where it went on).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub step: String,
    /// `applied`, `already applied`, `dry run`.
    pub status: String,
    pub examined: u64,
    pub copied: u64,
    pub skipped: u64,
    pub conflicts: u64,
    pub resumed_from: Option<String>,
}

const NAMESPACE: &str = "migrations";

/// A request with exponential back-off (honoring `Retry-After`): 429, 5xx and no answer are
/// sent again.
pub(crate) fn call_with_retry(api: &mut dyn Api, retries: u32, backoff: Duration, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
    let mut wait = backoff;
    for attempt in 0.. {
        match api.call(method, path, body) {
            Err(e) if e.retryable() && attempt < retries => {
                let delay = e.retry_after.map_or(wait, |ra| ra.max(wait));
                std::thread::sleep(delay);
                wait = (wait * 2).min(Duration::from_secs(30));
            }
            r => return r,
        }
    }
    unreachable!()
}

/// The node count a 403 names when a listing asked for more than the profile's `list ... limit N`
/// grants ("profile P: list PATH grants at most N nodes per call"); `None` for any other answer.
pub(crate) fn grant_limit(e: &ApiError) -> Option<usize> {
    if e.status != 403 {
        return None;
    }
    let d = e.detail();
    let rest = d.split("grants at most ").nth(1)?;
    rest.split_whitespace().next()?.parse().ok().filter(|n| *n >= 1)
}

/// A listing request at `*page` nodes. When the page size was not asked for (`explicit` false) and
/// the profile grants fewer nodes per call, the page becomes the grant's limit and the request is
/// sent again (#263); an explicit `--page` is the caller's to correct.
pub(crate) fn call_listing(
    api: &mut dyn Api,
    retries: u32,
    backoff: Duration,
    page: &mut usize,
    explicit: bool,
    url: &dyn Fn(usize) -> String,
) -> Result<Value, ApiError> {
    loop {
        match call_with_retry(api, retries, backoff, "GET", &url(*page), None) {
            Err(e) if !explicit => match grant_limit(&e) {
                Some(n) if n < *page => *page = n,
                _ => return Err(e),
            },
            r => return r,
        }
    }
}

/// A request with the back-off of the options: 429, 5xx and no answer are sent again.
fn call_with(api: &mut dyn Api, opts: &Options, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
    call_with_retry(api, opts.retries, opts.backoff, method, path, body)
}

pub struct Runner<'a> {
    pub api: &'a mut dyn Api,
    pub opts: Options,
    /// Called with each progress line (a page finished, a step started or done).
    pub progress: &'a mut dyn FnMut(&str),
    /// Called after each checkpoint (a test's kill point).
    pub after_checkpoint: Option<&'a mut dyn FnMut(u64) -> Result<(), String>>,
    checkpoints: u64,
}

impl<'a> Runner<'a> {
    pub fn new(api: &'a mut dyn Api, opts: Options, progress: &'a mut dyn FnMut(&str)) -> Runner<'a> {
        Runner { api, opts, progress, after_checkpoint: None, checkpoints: 0 }
    }

    fn call(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        call_with(self.api, &self.opts, method, path, body)
    }

    fn state_get(&mut self, name: &str) -> Result<Option<(Value, u64)>, String> {
        match self.call("POST", "/v1/state/get", Some(&json!({"namespace": [NAMESPACE], "key": name}))) {
            Ok(v) => Ok(Some((v["value"].clone(), v["version"].as_u64().unwrap_or(0)))),
            Err(e) if e.status == 404 => Ok(None),
            Err(e) => Err(format!("reading the history of {name}: {e}")),
        }
    }

    fn state_put(&mut self, name: &str, value: &Value) -> Result<(), String> {
        self.call("POST", "/v1/state/put", Some(&json!({"namespace": [NAMESPACE], "key": name, "value": value})))
            .map(|_| ())
            .map_err(|e| format!("recording the history of {name}: {e}"))
    }

    /// Runs the steps in order. A step recorded as finished is not run again; one recorded as
    /// running goes on after its last node. A step whose text changed since it was recorded is
    /// refused: a change is a new step.
    pub fn run(&mut self, steps: &[Step]) -> Result<Vec<Report>, String> {
        let mut seen = BTreeMap::new();
        for s in steps {
            if seen.insert(&s.name, ()).is_some() {
                return Err(format!("two steps are named {}", s.name));
            }
        }
        let mut out = vec![];
        for s in steps {
            out.push(self.run_step(s)?);
        }
        Ok(out)
    }

    fn run_step(&mut self, s: &Step) -> Result<Report, String> {
        let mut rep = Report { step: s.name.clone(), ..Report::default() };
        let rec = self.state_get(&s.name)?;
        let (mut cursor, mut done_before) = (None, (0u64, 0u64, 0u64));
        if let Some((v, _)) = &rec {
            if v["hash"].as_str() != Some(&s.hash) {
                return Err(format!("{}: the step was changed after it was recorded (hash {}); a change is a new step", s.name, v["hash"]));
            }
            if v["status"] == "done" {
                rep.status = "already applied".into();
                (self.progress)(&format!("{}: already applied", s.name));
                return Ok(rep);
            }
            cursor = v["cursor"].as_str().map(String::from);
            done_before = (v["examined"].as_u64().unwrap_or(0), v["copied"].as_u64().unwrap_or(0), v["skipped"].as_u64().unwrap_or(0));
        }
        rep.resumed_from = cursor.clone();
        (self.progress)(&match &cursor {
            Some(c) => format!("{}: {} copy {} into {}; resuming after {c}", s.name, s.types.join("/"), s.from, s.to),
            None => format!("{}: {} copy {} into {}", s.name, s.types.join("/"), s.from, s.to),
        });
        let resume: Option<Vec<String>> = match &cursor {
            Some(c) => {
                let segs: Vec<&str> = c.split('/').collect();
                if segs.len() != 2 * s.types.len() {
                    return Err(format!("{}: the recorded position {c:?} does not fit the type path", s.name));
                }
                Some(segs.iter().skip(1).step_by(2).map(|x| x.to_string()).collect())
            }
            None => None,
        };
        if self.opts.concurrency == 0 || self.opts.concurrency > 64 {
            return Err("concurrency takes 1 to 64".into());
        }
        if self.opts.concurrency > 1 && !self.opts.dry_run && self.api.fork().is_none() {
            return Err("this API cannot be shared between threads: concurrency above 1 is not available".into());
        }
        let mut w = Walk { step: s, rep: &mut rep, last: cursor, base: done_before, version: None };
        self.walk(&mut w, 0, "", resume.as_deref())?;
        let (last, base, version) = (w.last.clone(), w.base, w.version.clone());
        if self.opts.dry_run {
            rep.status = "dry run".into();
            (self.progress)(&format!("{}: dry run: {} examined, {} would be copied, {} already hold the value", s.name, rep.examined, rep.copied, rep.skipped));
            return Ok(rep);
        }
        let record = json!({"status": "done", "hash": s.hash, "cursor": last, "examined": base.0 + rep.examined, "copied": base.1 + rep.copied,
            "skipped": base.2 + rep.skipped, "database_version": version});
        self.state_put(&s.name, &record)?;
        rep.status = "applied".into();
        (self.progress)(&format!(
            "{}: applied: {} examined, {} copied, {} already held the value, {} retried after a concurrent write",
            s.name, rep.examined, rep.copied, rep.skipped, rep.conflicts
        ));
        Ok(rep)
    }

    fn checkpoint(&mut self, w: &mut Walk) -> Result<(), String> {
        if self.opts.dry_run {
            return Ok(());
        }
        let Some(last) = w.last.clone() else { return Ok(()) };
        let rec = json!({"status": "running", "hash": w.step.hash, "cursor": last, "examined": w.base.0 + w.rep.examined, "copied": w.base.1 + w.rep.copied,
            "skipped": w.base.2 + w.rep.skipped});
        self.state_put(&w.step.name, &rec)?;
        self.checkpoints += 1;
        let n = self.checkpoints;
        (self.progress)(&format!("{}: {} examined, {} copied, at {last}", w.step.name, w.rep.examined, w.rep.copied));
        if let Some(f) = self.after_checkpoint.as_mut() {
            f(n)?;
        }
        Ok(())
    }

    /// One level: the listing of `types[level]` under `parent`, every node either copied (the
    /// last level) or walked into. `resume` is the key at each level of the node that was done
    /// last: the listing goes on after it, having first finished the nodes below it.
    fn walk(&mut self, w: &mut Walk, level: usize, parent: &str, resume: Option<&[String]>) -> Result<(), String> {
        let leaf = level + 1 == w.step.types.len();
        let list = if level == 0 { w.step.types[0].clone() } else { format!("{parent}/{}", w.step.types[level]) };
        let mut after: Option<String> = None;
        if let Some(r) = resume {
            if !leaf {
                self.walk(w, level + 1, &format!("{list}/{}", r[0]), Some(&r[1..]))?;
            }
            after = Some(r[0].clone());
        }
        loop {
            let (mut size, explicit) = (self.opts.page.clamp(1, 1000), self.opts.page_explicit);
            let q = |n: usize| {
                let mut q = format!("/v1/aggregates/{list}?limit={n}");
                if let Some(a) = &after {
                    q.push_str(&format!("&after={a}"));
                }
                q
            };
            let page = match call_listing(self.api, self.opts.retries, self.opts.backoff, &mut size, explicit, &q) {
                Ok(p) => p,
                // A parent that was deleted since the position was recorded has no children.
                Err(e) if e.status == 404 && resume.is_some() && after.is_some() && level > 0 => return Ok(()),
                Err(e) => return Err(format!("{}: listing {list}: {e}", w.step.name)),
            };
            self.opts.page = size;
            let nodes = page["nodes"].as_array().cloned().unwrap_or_default();
            if leaf && self.opts.concurrency > 1 && !self.opts.dry_run && nodes.len() > 1 {
                self.copy_page(w, &nodes)?;
            } else {
                for node in nodes {
                    let path = node["path"].as_str().ok_or("a node without a path")?.to_string();
                    if leaf {
                        copy(self.api, &self.opts, w.step, &mut *w.rep, &mut w.version, &node, &path)?;
                        w.last = Some(path);
                    } else {
                        self.walk(w, level + 1, &path, None)?;
                    }
                }
            }
            if leaf {
                self.checkpoint(w)?;
            }
            match page["next"].as_str() {
                Some(n) => after = Some(n.to_string()),
                None => return Ok(()),
            }
        }
    }

    /// The nodes of one page, copied by `concurrency` threads at the same time. The page ends
    /// when every node is done, then its last node is the position that is recorded; a failure
    /// of any node fails the page and nothing of it is recorded.
    fn copy_page(&mut self, w: &mut Walk, nodes: &[Value]) -> Result<(), String> {
        let n = self.opts.concurrency.min(nodes.len());
        let mut handles: Vec<Box<dyn Api + Send>> =
            (0..n).map(|_| self.api.fork().ok_or("this API cannot be shared between threads")).collect::<Result<_, _>>()?;
        let (opts, step) = (&self.opts, w.step);
        let parts: Vec<(Report, Option<String>, Result<(), String>)> = std::thread::scope(|sc| {
            let hs: Vec<_> = handles
                .iter_mut()
                .enumerate()
                .map(|(t, api)| {
                    sc.spawn(move || {
                        let (mut rep, mut version) = (Report::default(), None);
                        let mut res = Ok(());
                        for node in nodes.iter().skip(t).step_by(n) {
                            let Some(path) = node["path"].as_str() else {
                                res = Err("a node without a path".to_string());
                                break;
                            };
                            if let Err(e) = copy(&mut **api, opts, step, &mut rep, &mut version, node, path) {
                                res = Err(e);
                                break;
                            }
                        }
                        (rep, version, res)
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap_or_else(|_| (Report::default(), None, Err("a copy thread panicked".into())))).collect()
        });
        let mut first_err = None;
        for (rep, version, res) in parts {
            w.rep.examined += rep.examined;
            w.rep.copied += rep.copied;
            w.rep.skipped += rep.skipped;
            w.rep.conflicts += rep.conflicts;
            // The version of the last write: the highest of the threads'.
            if let Some(v) = version {
                let newer = w.version.as_ref().is_none_or(|o| o.parse::<u64>().unwrap_or(0) < v.parse::<u64>().unwrap_or(0));
                if newer {
                    w.version = Some(v);
                }
            }
            if let Err(e) = res {
                first_err.get_or_insert(e);
            }
        }
        if let Some(e) = first_err {
            return Err(e);
        }
        w.last = nodes.last().and_then(|n| n["path"].as_str()).map(String::from);
        Ok(())
    }
}

/// One node: the copy guarded by a `check` of the old value; a node whose old value changed
/// meanwhile is read again and copied again (412), one that was deleted is skipped.
fn copy(api: &mut dyn Api, opts: &Options, step: &Step, rep: &mut Report, version: &mut Option<String>, node: &Value, path: &str) -> Result<(), String> {
    let (to, from) = (&step.to, &step.from);
    let mut node = node.clone();
    for attempt in 0..=opts.contention {
        let f = &node["fields"];
        let old = f.get(from).ok_or_else(|| format!("{path}: the profile shows no field {from} (is the name right, and the field granted?)"))?.clone();
        let new = f.get(to).ok_or_else(|| format!("{path}: no field {to} (apply the schema that adds it first, and grant `update ... fields({to})`)"))?;
        if attempt == 0 {
            rep.examined += 1;
        }
        if equal_values(&old, new) || (step.only_default && !is_default(new)) {
            rep.skipped += 1;
            return Ok(());
        }
        if opts.dry_run {
            rep.copied += 1;
            return Ok(());
        }
        let ops = json!({"ops": [{"op": "check", "path": path, "where": {from: old}}, {"op": "update", "path": path, "fields": {to: old}}]});
        match call_with(api, opts, "POST", "/v1/txn", Some(&ops)) {
            Ok(r) => {
                *version = r["version"].as_str().map(String::from).or_else(|| r["version"].as_u64().map(|v| v.to_string()));
                rep.copied += 1;
                return Ok(());
            }
            // The old value changed since it was read: read the node again and copy that.
            Err(e) if e.status == 412 && e.body["field"].as_str() == Some(from) => {
                rep.conflicts += 1;
                node = match call_with(api, opts, "GET", &format!("/v1/aggregates/{path}"), None) {
                    Ok(n) => n,
                    Err(e) if e.status == 404 => return Ok(()),
                    Err(e) => return Err(format!("{path}: {e}")),
                };
            }
            Err(e) if e.status == 404 => return Ok(()),
            Err(e) => return Err(format!("{path}: {e}")),
        }
    }
    Err(format!("{path}: {from} changed {} times while it was copied; stop the writers or copy later", opts.contention + 1))
}

struct Walk<'s> {
    step: &'s Step,
    rep: &'s mut Report,
    last: Option<String>,
    base: (u64, u64, u64),
    version: Option<String>,
}

fn is_default(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty() || num(s).is_some_and(|(_, int, frac)| int.is_empty() && frac.is_empty()),
        _ => false,
    }
}

/// A decimal text split into sign, integer digits without leading zeros, fraction digits without trailing zeros.
fn num(s: &str) -> Option<(bool, String, String)> {
    let (neg, rest) = match s.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, s.strip_prefix('+').unwrap_or(s)),
    };
    let (i, f) = rest.split_once('.').unwrap_or((rest, ""));
    if (i.is_empty() && f.is_empty()) || !i.bytes().chain(f.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (i, f) = (i.trim_start_matches('0').to_string(), f.trim_end_matches('0').to_string());
    Some((neg && !(i.is_empty() && f.is_empty()), i, f))
}

/// The same value: equal JSON, or the same number written with another scale ("12.5" and "12.50").
fn equal_values(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (Value::String(x), Value::String(y)) => matches!((num(x), num(y)), (Some(p), Some(q)) if p == q),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_is_one_statement() {
        let s = parse_step("V1", "# copy\nfor Customer/Account set balance_v2 = balance where balance_v2 = default\n").unwrap();
        assert_eq!(
            (s.types.clone(), s.to.as_str(), s.from.as_str(), s.only_default),
            (vec!["Customer".to_string(), "Account".to_string()], "balance_v2", "balance", true)
        );
        assert!(parse_step("V1", "for A/* set x = y").is_err());
        assert!(parse_step("V1", "for A set x = y where z = default").is_err());
        assert!(parse_step("V1", "for A set x = y\nfor A set z = y").is_err());
        assert!(parse_step("V1", "").is_err());
    }

    #[test]
    fn decimals_are_compared_by_value() {
        assert!(equal_values(&json!("12.50"), &json!("12.5000")));
        assert!(equal_values(&json!("-0.00"), &json!("0")));
        assert!(!equal_values(&json!("12.50"), &json!("12.51")));
        assert!(is_default(&json!("0.00")) && is_default(&json!("")) && is_default(&json!(0)) && !is_default(&json!("0.01")));
    }

    /// A server that lists at most `max` nodes per call, as a profile `list T limit N` does: more is
    /// 403 with the grant's message (guard.rs). Issue 263.
    struct Limited {
        max: usize,
        asked: Vec<usize>,
    }
    impl Api for Limited {
        fn call(&mut self, _m: &str, path: &str, _b: Option<&Value>) -> Result<Value, ApiError> {
            let n: usize = path.split("limit=").nth(1).and_then(|r| r.split('&').next()).unwrap().parse().unwrap();
            self.asked.push(n);
            if n > self.max {
                return Err(ApiError::new(403, format!("profile teller: list Customer grants at most {} nodes per call", self.max)));
            }
            Ok(json!({"nodes": [], "version": 1}))
        }
    }

    #[test]
    fn a_default_page_follows_the_grants_limit_and_an_explicit_one_does_not() {
        let mut a = Limited { max: 50, asked: vec![] };
        let mut page = 100;
        let url = |n: usize| format!("/v1/aggregates/Customer?limit={n}");
        call_listing(&mut a, 0, Duration::ZERO, &mut page, false, &url).unwrap();
        assert_eq!((page, a.asked.clone()), (50, vec![100, 50]));
        let mut b = Limited { max: 50, asked: vec![] };
        let mut page = 100;
        let e = call_listing(&mut b, 0, Duration::ZERO, &mut page, true, &url).unwrap_err();
        assert_eq!((e.status, page, b.asked.clone()), (403, 100, vec![100]));
    }
}
