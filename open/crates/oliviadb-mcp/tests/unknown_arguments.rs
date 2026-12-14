// SPDX-License-Identifier: Apache-2.0
//! Unknown arguments of a tool call (issue 95). Reference: the MCP specification's tool
//! definitions (`inputSchema` is JSON Schema; the schema of every tool here says
//! `additionalProperties: false`, JSON Schema 2020-12 section 10.3.2.3), so a call with an
//! argument the schema does not declare does not satisfy it: it is refused as a tool error
//! (`isError`, MCP "Tool Execution Errors") that names the argument.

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
fn an_argument_the_tool_does_not_declare_is_refused_by_name() {
    let e = env("unknown-args");
    let srv = agent(&e, "ann", &[]);
    let r = call(&srv, "memory_attribute", json!({"attr": "eval_tags", "many": true}));
    assert_eq!(r["isError"], json!(true), "{r}");
    let t = text(&r);
    assert!(t.contains("unknown argument `many`") && t.contains("cardinality"), "{t}");
    // Nothing changed: the attribute is still one-valued.
    let r = call(&srv, "memory_attribute", json!({"attr": "eval_tags"}));
    assert!(text(&r).contains("one"), "{}", text(&r));
    let r = call(&srv, "memory_recall", json!({"query": "ledger service", "budget": 200, "bogus_param": 1}));
    assert_eq!(r["isError"], json!(true), "{r}");
    assert!(text(&r).contains("`bogus_param`") && text(&r).contains("budget"), "{}", text(&r));
    // A typo gets its suggestion; declared arguments still work.
    let r = call(&srv, "memory_recall", json!({"query": "x", "min_scor": 0.1}));
    assert!(text(&r).contains("did you mean `min_score`"), "{}", text(&r));
    let r = call(&srv, "memory_recall", json!({"query": "x", "budget": 200}));
    assert!(r["isError"].is_null(), "{r}");
}

#[test]
fn every_tool_schema_forbids_extra_properties() {
    let e = env("unknown-schema");
    let srv = agent(&e, "ann", &[]);
    let r = rpc(&srv, "tools/list", json!({}));
    for t in r["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["inputSchema"]["additionalProperties"], json!(false), "{}", t["name"]);
    }
}
