// SPDX-License-Identifier: Apache-2.0
//! The scale of recall scores (issue 97). `memory_recall` scores are a weighted sum of natural
//! logarithms (`oliviadb_memory::memory`, "Node score: sum of logs"), so they are usually
//! negative; the answer names the scale (`score_scale`, as `state_search` does) and a
//! `min_score` of 0 that leaves nothing says why.
use oliviadb_mcp::{Profile, Server};
use oliviadb_memory::{Config, Memory};
use serde_json::{Value, json};
use std::sync::Arc;

#[allow(dead_code)]
const V: &str = "2026-07-28";

fn meta() -> Value {
    json!({"io.modelcontextprotocol/protocolVersion": V, "io.modelcontextprotocol/clientInfo": {"name": "t", "version": "1"}, "io.modelcontextprotocol/clientCapabilities": {}})
}

fn rpc(srv: &Server, method: &str, mut params: Value) -> Value {
    params["_meta"] = meta();
    let r = srv.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}));
    r.into_iter().last().expect("a response")
}

/// The result object of a tool call (panics on a protocol error).
fn call(srv: &Server, name: &str, args: Value) -> Value {
    let r = rpc(srv, "tools/call", json!({"name": name, "arguments": args}));
    r.get("result").cloned().unwrap_or_else(|| panic!("{name}: {r}"))
}

fn text(r: &Value) -> String {
    r["content"][0]["text"].as_str().unwrap_or_default().to_string()
}

struct Env {
    mem: Arc<Memory>,
    dir: std::path::PathBuf,
    _clock: Arc<oliviadb_core::clock::ManualClock>,
}

fn env(name: &str) -> Env {
    let dir = std::env::temp_dir().join(format!("oliviadb-mcp-issues-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let clock = Arc::new(oliviadb_core::clock::ManualClock::new(1_800_000_000_000));
    let mut cfg = Config::new(&dir, oliviadb_testkit::key("master-issues"));
    cfg.clock = clock.clone();
    let mem = Arc::new(Memory::open(cfg).unwrap());
    Env { mem, dir, _clock: clock }
}

impl Drop for Env {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn agent(e: &Env, principal: &str, teams: &[&str]) -> Server {
    Server::new(e.mem.clone(), "acme", principal, teams.iter().map(|t| t.to_string()).collect(), vec![Profile::Read, Profile::Memory, Profile::Admin])
}

#[test]
fn recall_names_its_score_scale_and_explains_an_empty_pack_under_a_minimum_of_zero() {
    let e = env("recall-scale");
    let srv = agent(&e, "ann", &[]);
    let r = call(&srv, "memory_remember", json!({"step_id": "s1", "thread": "t", "text": "the ledger service posts every transfer once"}));
    assert!(r["isError"].is_null(), "{r}");
    let r = call(&srv, "memory_recall", json!({"query": "ledger service", "budget": 400}));
    assert_eq!(r["structuredContent"]["score_scale"], json!("log-sum"), "{r}");
    let items = r["structuredContent"]["items"].as_array().unwrap();
    assert!(!items.is_empty(), "{r}");
    let best = items[0]["score"].as_f64().unwrap();
    assert!(best < 0.0, "scores of this scale are logs: {best}");
    let r = call(&srv, "memory_recall", json!({"query": "ledger service", "budget": 400, "min_score": 0}));
    assert!(r["structuredContent"]["items"].as_array().unwrap().is_empty(), "{r}");
    assert!(text(&r).contains("log-sum") && text(&r).contains("usually negative"), "{}", text(&r));
    assert_eq!(r["structuredContent"]["score_scale"], json!("log-sum"));
    // A minimum on the scale keeps the match.
    let r = call(&srv, "memory_recall", json!({"query": "ledger service", "budget": 400, "min_score": best - 1.0}));
    assert!(!r["structuredContent"]["items"].as_array().unwrap().is_empty(), "{r}");
    let tools = rpc(&srv, "tools/list", json!({}));
    let d = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "memory_recall").unwrap()["inputSchema"]["properties"]["min_score"]["description"].as_str().unwrap().to_string();
    assert!(d.contains("log-sum") && d.contains("negative"), "{d}");
}
