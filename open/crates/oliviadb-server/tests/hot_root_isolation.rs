// SPDX-License-Identifier: Apache-2.0
//! Deterministic concurrency and isolation tests under ONE hot root record (`HotRoot/R0`,
//! issue 208), covering sibling child branches for:
//!
//! * **(a) No shared index** (`BranchA`, `BranchB`):
//!   `spec/schema.md` 6.2 & `spec/server-limits.md` 7 require serializable, all-or-none
//!   transactions (`txn scope aggregate` admits any number of child branches under one root).
//!   Each node's path key (`spec/path-keys.md`) is distinct, and writing a child reads the
//!   parent only to confirm it exists without mutating it. Independent child branches under
//!   the same hot root therefore do not conflict or block each other (~0 aborts, 1 attempt
//!   per transaction), while overlapping writes or cross-branch write skew abort the stale
//!   transaction with 412 (`precondition-failed`).
//!
//! * **(b) Shared synchronous non-unique secondary index** (`IdxBranch`, `idx_by_tag`):
//!   `spec/schema.md` 2, 3, 6.2: synchronous indexes are maintained inside the same
//!   serializable transaction as the node write. Because non-unique index entries include the
//!   node key in their storage key, independent child branches writing equal indexed values
//!   write disjoint index keys and do not conflict or abort each other; conflicts occur only
//!   when transactions contend on the same node.
//!
//! * **(c) Shared synchronous unique secondary index** (`UniqBranch`, `uniq_by_code`):
//!   `spec/schema.md` 3, 6.2 & `spec/server-limits.md` 7: uniqueness is enforced synchronously
//!   within the serializable transaction. Unique index entries are keyed by the indexed value
//!   alone (without the node key), so two transactions on independent child branches claiming
//!   the same unique value conflict on that shared index entry: serial order requires the
//!   second to abort with 409 (`conflict`), even when its own node was unchanged. Disjoint
//!   unique values do not conflict.
//!
//! * **(d) Cascading deletes** (`Target` <- `Dep` `on delete cascade` -> `Leaf`):
//!   `spec/schema.md` 3, 6.2 & `spec/server-limits.md` 7: `on delete cascade` and hierarchical
//!   subtree deletes execute inside the same serializable transaction. Derived writes on
//!   cascaded sibling branches conflict with concurrent updates to those branches (412) and
//!   with concurrent inserts referencing the deleted target (422 if ordered after, or
//!   cascade-deleted on retry if ordered before — zero orphans), while unrelated sibling
//!   branches under the same hot root do not conflict.

mod common;

use common::T;
use serde_json::{Value, json};
use std::sync::{Arc, Barrier};
use std::time::Instant;

const SCHEMA: &str = r#"schema hotroot version 1
aggregate HotRoot {
  key id: string(16)
  1 label: string(32)

  child BranchA [id: string(16)] unique {
    1 val: text
  }
  child BranchB [id: string(16)] unique {
    1 val: text
  }
  child IdxBranch [id: string(16)] unique {
    1 tag: string(16)
    2 val: text
  }
  child UniqBranch [id: string(16)] unique {
    1 code: string(32)
    2 val: text
  }
  child Target [id: string(16)] unique {
    1 val: text
  }
  child Dep [id: string(16)] unique {
    1 target: ref ../Target on delete cascade
    2 val: text
    child Leaf [id: string(16)] unique {
      1 val: text
    }
  }
}

index idx_by_tag   on HotRoot/IdxBranch(tag)
index uniq_by_code on HotRoot/UniqBranch(code) unique

profile teller for service "svc" {
  txn scope aggregate
  get    HotRoot/{id}
  insert HotRoot
  update HotRoot/{id} fields(label)

  get    HotRoot/{id}/BranchA/{k}
  insert HotRoot/{id}/BranchA
  update HotRoot/{id}/BranchA/{k} fields(val)
  delete HotRoot/{id}/BranchA/{k}

  get    HotRoot/{id}/BranchB/{k}
  insert HotRoot/{id}/BranchB
  update HotRoot/{id}/BranchB/{k} fields(val)
  delete HotRoot/{id}/BranchB/{k}

  get    HotRoot/{id}/IdxBranch/{k}
  insert HotRoot/{id}/IdxBranch
  update HotRoot/{id}/IdxBranch/{k} fields(tag, val)
  delete HotRoot/{id}/IdxBranch/{k}
  lookup idx_by_tag -> HotRoot

  get    HotRoot/{id}/UniqBranch/{k}
  insert HotRoot/{id}/UniqBranch
  update HotRoot/{id}/UniqBranch/{k} fields(code, val)
  delete HotRoot/{id}/UniqBranch/{k}
  lookup uniq_by_code -> HotRoot

  get    HotRoot/{id}/Target/{k}
  insert HotRoot/{id}/Target
  update HotRoot/{id}/Target/{k} fields(val)
  delete HotRoot/{id}/Target/{k}

  get    HotRoot/{id}/Dep/{k}
  insert HotRoot/{id}/Dep
  update HotRoot/{id}/Dep/{k} fields(target, val)
  delete HotRoot/{id}/Dep/{k}

  get    HotRoot/{id}/Dep/{k}/Leaf/{s}
  insert HotRoot/{id}/Dep/{k}/Leaf
  update HotRoot/{id}/Dep/{k}/Leaf/{s} fields(val)
  delete HotRoot/{id}/Dep/{k}/Leaf/{s}
}
"#;

fn setup(name: &str) -> T {
    let t = T::with_schema(&format!("hotroot-{name}"), SCHEMA);
    t.ok("POST", "/v1/aggregates/HotRoot/R0", json!({"fields": {"label": "hot"}}));
    t
}

fn ver(v: &Value) -> Value {
    v["version"].clone()
}

fn lookup_paths(t: &T, index: &str, key: &str) -> Vec<String> {
    let r = t.ok("GET", &format!("/v1/lookup/{index}?key={key}&limit=100"), Value::Null);
    let mut paths: Vec<String> = r["results"].as_array().unwrap().iter().map(|x| x["path"].as_str().unwrap().to_string()).collect();
    paths.sort();
    paths
}

// ---- (a) No shared index --------------------------------------------------------

#[test]
fn a_conflicting_update_on_same_child_branch_aborts_stale_txn() {
    let t = setup("a-conflict");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/BranchA/k0", json!({"fields": {"val": "0"}}));
    let v0 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null));

    // T1 commits first: must succeed.
    let r1 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/BranchA/k0", "since": v0},
            {"op": "update", "path": "HotRoot/R0/BranchA/k0", "fields": {"val": "t1"}},
        ]))
        .unwrap();
    assert_eq!(r1["attempts"], 1);

    // T2 read the same version v0: serial order requires T2 to abort with 412.
    let e2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/BranchA/k0", "since": v0},
            {"op": "update", "path": "HotRoot/R0/BranchA/k0", "fields": {"val": "t2"}},
        ]))
        .unwrap_err();
    assert_eq!(e2.status, 412, "{}", e2.detail);
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null)["fields"]["val"], "t1");
}

#[test]
fn a_write_skew_across_sibling_branches_aborts_second_txn() {
    let t = setup("a-skew");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/BranchA/k0", json!({"fields": {"val": "on"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/BranchB/k1", json!({"fields": {"val": "on"}}));
    let va = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null));
    let vb = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchB/k1", Value::Null));

    // T1 reads both branches and turns BranchA off: succeeds.
    t.txn(json!([
        {"op": "unchanged", "path": "HotRoot/R0/BranchA/k0", "since": va},
        {"op": "unchanged", "path": "HotRoot/R0/BranchB/k1", "since": vb},
        {"op": "update", "path": "HotRoot/R0/BranchA/k0", "fields": {"val": "off"}},
    ]))
    .unwrap();

    // T2 read both branches at the same snapshot and tries to turn BranchB off:
    // serializability forbids write skew, so T2 must abort with 412.
    let e2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/BranchA/k0", "since": va},
            {"op": "unchanged", "path": "HotRoot/R0/BranchB/k1", "since": vb},
            {"op": "update", "path": "HotRoot/R0/BranchB/k1", "fields": {"val": "off"}},
        ]))
        .unwrap_err();
    assert_eq!(e2.status, 412, "{}", e2.detail);
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null)["fields"]["val"], "off");
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchB/k1", Value::Null)["fields"]["val"], "on");
}

#[test]
fn a_independent_sibling_branches_do_not_conflict() {
    let t = setup("a-indep");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/BranchA/k0", json!({"fields": {"val": "a0"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/BranchB/k1", json!({"fields": {"val": "b0"}}));
    let va = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null));
    let vb = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchB/k1", Value::Null));

    // T1 commits on BranchA; T2 (reading from before T1) commits on BranchB: neither blocks.
    let r1 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/BranchA/k0", "since": va},
            {"op": "update", "path": "HotRoot/R0/BranchA/k0", "fields": {"val": "a1"}},
        ]))
        .unwrap();
    let r2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/BranchB/k1", "since": vb},
            {"op": "update", "path": "HotRoot/R0/BranchB/k1", "fields": {"val": "b1"}},
        ]))
        .unwrap();
    assert_eq!(r1["attempts"], 1);
    assert_eq!(r2["attempts"], 1);
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null)["fields"]["val"], "a1");
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchB/k1", Value::Null)["fields"]["val"], "b1");
}

#[test]
fn a_independent_branches_under_hot_root_have_zero_aborts_and_no_blocking() {
    let t = Arc::new(setup("a-measure"));
    let threads = 8usize;
    let each = 50usize;
    for th in 0..threads {
        t.ok("POST", &format!("/v1/aggregates/HotRoot/R0/BranchA/c{th}"), json!({"fields": {"val": "0"}}));
        t.ok("POST", &format!("/v1/aggregates/HotRoot/R0/BranchB/c{th}"), json!({"fields": {"val": "0"}}));
    }

    let start_barrier = Arc::new(Barrier::new(threads));
    let results: Vec<(usize, Vec<u64>, Vec<u128>)> = std::thread::scope(|s| {
        (0..threads)
            .map(|th| {
                let t = t.clone();
                let b = start_barrier.clone();
                s.spawn(move || {
                    let pa = format!("HotRoot/R0/BranchA/c{th}");
                    let pb = format!("HotRoot/R0/BranchB/c{th}");
                    let mut aborts = 0usize;
                    let mut attempts = Vec::with_capacity(each);
                    let mut wait_us = Vec::with_capacity(each);
                    b.wait();
                    for i in 1..=each {
                        let na = t.ok("GET", &format!("/v1/aggregates/{pa}"), Value::Null);
                        let nb = t.ok("GET", &format!("/v1/aggregates/{pb}"), Value::Null);
                        let t0 = Instant::now();
                        match t.txn(json!([
                            {"op": "unchanged", "path": pa, "since": na["version"]},
                            {"op": "unchanged", "path": pb, "since": nb["version"]},
                            {"op": "update", "path": pa, "fields": {"val": i.to_string()}},
                            {"op": "update", "path": pb, "fields": {"val": i.to_string()}},
                        ])) {
                            Ok(r) => {
                                wait_us.push(t0.elapsed().as_micros());
                                attempts.push(r["attempts"].as_u64().unwrap());
                            }
                            Err(_) => aborts += 1,
                        }
                    }
                    (aborts, attempts, wait_us)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });

    let total = threads * each;
    let aborts: usize = results.iter().map(|(a, _, _)| *a).sum();
    let all_attempts: Vec<u64> = results.iter().flat_map(|(_, a, _)| a.iter().copied()).collect();
    let mut all_us: Vec<u128> = results.iter().flat_map(|(_, _, w)| w.iter().copied()).collect();
    all_us.sort_unstable();
    let p50 = all_us[all_us.len() / 2];
    let p99 = all_us[(all_us.len() * 99) / 100];
    let max_att = all_attempts.iter().copied().max().unwrap_or(0);
    eprintln!("hotroot (a) disjoint: {total} txns, aborts={aborts}, max_attempts={max_att}, wait_us(p50={p50} p99={p99})");

    // Independent branches under ONE hot root must have 0 aborts and 0 retries (attempts == 1).
    assert_eq!(aborts, 0, "spurious aborts on disjoint child branches under one hot root");
    assert_eq!(max_att, 1, "spurious optimistic retries on disjoint child branches under one hot root");
    for th in 0..threads {
        assert_eq!(t.ok("GET", &format!("/v1/aggregates/HotRoot/R0/BranchA/c{th}"), Value::Null)["fields"]["val"], each.to_string());
        assert_eq!(t.ok("GET", &format!("/v1/aggregates/HotRoot/R0/BranchB/c{th}"), Value::Null)["fields"]["val"], each.to_string());
    }
}

// ---- (b) Shared synchronous non-unique secondary index --------------------------

#[test]
fn b_disjoint_branches_writing_same_secondary_index_tag_do_not_conflict() {
    let t = setup("b-indep");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/IdxBranch/b0", json!({"fields": {"tag": "init0", "val": "0"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/IdxBranch/b1", json!({"fields": {"tag": "init1", "val": "0"}}));
    let v0 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/IdxBranch/b0", Value::Null));
    let v1 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/IdxBranch/b1", Value::Null));

    // Both branches write the same non-unique secondary index key `tag = "shared"`:
    // non-unique entries append the node key, so both commit with 1 attempt and 0 aborts.
    let r1 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/IdxBranch/b0", "since": v0},
            {"op": "update", "path": "HotRoot/R0/IdxBranch/b0", "fields": {"tag": "shared", "val": "v1"}},
        ]))
        .unwrap();
    let r2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/IdxBranch/b1", "since": v1},
            {"op": "update", "path": "HotRoot/R0/IdxBranch/b1", "fields": {"tag": "shared", "val": "v2"}},
        ]))
        .unwrap();
    assert_eq!(r1["attempts"], 1);
    assert_eq!(r2["attempts"], 1);
    assert_eq!(lookup_paths(&t, "idx_by_tag", "shared"), vec!["HotRoot/R0/IdxBranch/b0", "HotRoot/R0/IdxBranch/b1"]);
    assert!(lookup_paths(&t, "idx_by_tag", "init0").is_empty());
    assert!(lookup_paths(&t, "idx_by_tag", "init1").is_empty());
}

#[test]
fn b_conflicting_update_on_same_indexed_branch_aborts_stale_txn() {
    let t = setup("b-conflict");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/IdxBranch/b0", json!({"fields": {"tag": "t0", "val": "0"}}));
    let v0 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/IdxBranch/b0", Value::Null));

    t.txn(json!([
        {"op": "unchanged", "path": "HotRoot/R0/IdxBranch/b0", "since": v0},
        {"op": "update", "path": "HotRoot/R0/IdxBranch/b0", "fields": {"tag": "t1", "val": "1"}},
    ]))
    .unwrap();

    // T2's stale update must abort with 412 and leave no index entry under "t2".
    let e2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/IdxBranch/b0", "since": v0},
            {"op": "update", "path": "HotRoot/R0/IdxBranch/b0", "fields": {"tag": "t2", "val": "2"}},
        ]))
        .unwrap_err();
    assert_eq!(e2.status, 412, "{}", e2.detail);
    assert_eq!(lookup_paths(&t, "idx_by_tag", "t1"), vec!["HotRoot/R0/IdxBranch/b0"]);
    assert!(lookup_paths(&t, "idx_by_tag", "t2").is_empty());
}

// ---- (c) Shared synchronous unique secondary index ------------------------------

#[test]
fn c_disjoint_branches_claiming_same_unique_key_aborts_second_txn() {
    let t = setup("c-conflict");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/UniqBranch/b0", json!({"fields": {"code": "u0", "val": "0"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/UniqBranch/b1", json!({"fields": {"code": "u1", "val": "0"}}));
    let v0 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/UniqBranch/b0", Value::Null));
    let v1 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/UniqBranch/b1", Value::Null));

    // T1 claims code "claimed" on b0: must succeed.
    t.txn(json!([
        {"op": "unchanged", "path": "HotRoot/R0/UniqBranch/b0", "since": v0},
        {"op": "update", "path": "HotRoot/R0/UniqBranch/b0", "fields": {"code": "claimed", "val": "from-b0"}},
    ]))
    .unwrap();

    // T2 updates disjoint branch b1 (still at v1!) to the same unique code "claimed":
    // serial order + unique index requires T2 to abort with 409 conflict.
    let e2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/UniqBranch/b1", "since": v1},
            {"op": "update", "path": "HotRoot/R0/UniqBranch/b1", "fields": {"code": "claimed", "val": "from-b1"}},
        ]))
        .unwrap_err();
    assert_eq!(e2.status, 409, "{}", e2.detail);
    assert!(e2.detail.contains("uniq_by_code") && e2.detail.contains("HotRoot/R0/UniqBranch/b0"), "{}", e2.detail);
    assert_eq!(lookup_paths(&t, "uniq_by_code", "claimed"), vec!["HotRoot/R0/UniqBranch/b0"]);
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/UniqBranch/b1", Value::Null)["fields"]["code"], "u1");
}

#[test]
fn c_disjoint_branches_claiming_distinct_unique_keys_do_not_conflict() {
    let t = setup("c-indep");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/UniqBranch/b0", json!({"fields": {"code": "u0", "val": "0"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/UniqBranch/b1", json!({"fields": {"code": "u1", "val": "0"}}));
    let v0 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/UniqBranch/b0", Value::Null));
    let v1 = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/UniqBranch/b1", Value::Null));

    let r1 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/UniqBranch/b0", "since": v0},
            {"op": "update", "path": "HotRoot/R0/UniqBranch/b0", "fields": {"code": "fresh0", "val": "1"}},
        ]))
        .unwrap();
    let r2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/UniqBranch/b1", "since": v1},
            {"op": "update", "path": "HotRoot/R0/UniqBranch/b1", "fields": {"code": "fresh1", "val": "2"}},
        ]))
        .unwrap();
    assert_eq!(r1["attempts"], 1);
    assert_eq!(r2["attempts"], 1);
    assert_eq!(lookup_paths(&t, "uniq_by_code", "fresh0"), vec!["HotRoot/R0/UniqBranch/b0"]);
    assert_eq!(lookup_paths(&t, "uniq_by_code", "fresh1"), vec!["HotRoot/R0/UniqBranch/b1"]);
}

#[test]
fn c_concurrent_race_for_same_unique_key_commits_exactly_one() {
    let t = Arc::new(setup("c-race"));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/UniqBranch/b0", json!({"fields": {"code": "init0", "val": "0"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/UniqBranch/b1", json!({"fields": {"code": "init1", "val": "0"}}));

    for round in 0..20 {
        let code = format!("race-{round}");
        let bar = Arc::new(Barrier::new(2));
        let statuses: Vec<u16> = std::thread::scope(|s| {
            ["b0", "b1"]
                .into_iter()
                .map(|br| {
                    let (t, bar, code) = (t.clone(), bar.clone(), code.clone());
                    s.spawn(move || {
                        bar.wait();
                        match t.txn(json!([{"op": "update", "path": format!("HotRoot/R0/UniqBranch/{br}"), "fields": {"code": code, "val": br}}])) {
                            Ok(_) => 200,
                            Err(e) => e.status,
                        }
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .map(|h| h.join().unwrap())
                .collect()
        });
        let mut sorted = statuses.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, vec![200, 409], "round {round}: {statuses:?}");
        assert_eq!(lookup_paths(&t, "uniq_by_code", &code).len(), 1, "round {round}");
    }
}

// ---- (d) Cascading deletes ------------------------------------------------------

#[test]
fn d_cascade_delete_aborts_concurrent_update_on_cascaded_sibling_branch() {
    let t = setup("d-upd");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Target/t1", json!({"fields": {"val": "target"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Dep/d1", json!({"fields": {"target": "t1", "val": "dep"}}));
    let vd = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/Dep/d1", Value::Null));

    // T1 deletes Target/t1 -> derived cascade deletes Dep/d1 on the sibling branch.
    let r1 = t.txn(json!([{"op": "delete", "path": "HotRoot/R0/Target/t1"}])).unwrap();
    assert_eq!(r1["results"][0]["deleted"], 2);

    // T2 read Dep/d1 at vd and attempts to update it: derived cascade write conflicts,
    // so T2 must abort with 412 and Dep/d1 remains deleted.
    let e2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/Dep/d1", "since": vd},
            {"op": "update", "path": "HotRoot/R0/Dep/d1", "fields": {"val": "stale"}},
        ]))
        .unwrap_err();
    assert_eq!(e2.status, 412, "{}", e2.detail);
    assert_eq!(t.run("GET", "/v1/aggregates/HotRoot/R0/Dep/d1", Value::Null).unwrap_err().status, 404);
}

#[test]
fn d_cascade_delete_aborts_concurrent_insert_referencing_deleted_target() {
    let t = Arc::new(setup("d-ins"));

    // Deterministic sequenced check: after Target/t0 is deleted, inserting a Dep referencing
    // t0 must abort (422 target does not exist), and a version-guarded insert aborts (412).
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Target/t0", json!({"fields": {"val": "0"}}));
    let vt = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/Target/t0", Value::Null));
    t.txn(json!([{"op": "delete", "path": "HotRoot/R0/Target/t0"}])).unwrap();

    let e_ref = t.txn(json!([{"op": "insert", "path": "HotRoot/R0/Dep/d0", "fields": {"target": "t0", "val": "x"}}])).unwrap_err();
    assert_eq!(e_ref.status, 422, "{}", e_ref.detail);

    let e_pre = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/Target/t0", "since": vt},
            {"op": "insert", "path": "HotRoot/R0/Dep/d0", "fields": {"target": "t0", "val": "x"}},
        ]))
        .unwrap_err();
    assert_eq!(e_pre.status, 412, "{}", e_pre.detail);
    assert_eq!(t.run("GET", "/v1/aggregates/HotRoot/R0/Dep/d0", Value::Null).unwrap_err().status, 404);

    // Concurrent barrier race: delete Target/tr vs insert Dep/dr referencing tr.
    // Whichever serial order wins, neither Target/tr nor an orphan Dep/dr may survive.
    for round in 1..=20 {
        let tid = format!("t{round}");
        let did = format!("d{round}");
        t.ok("POST", &format!("/v1/aggregates/HotRoot/R0/Target/{tid}"), json!({"fields": {"val": "0"}}));
        let bar = Arc::new(Barrier::new(2));
        let (r_del, r_ins) = std::thread::scope(|s| {
            let (t1, b1, tid1) = (t.clone(), bar.clone(), tid.clone());
            let h1 = s.spawn(move || {
                b1.wait();
                t1.txn(json!([{"op": "delete", "path": format!("HotRoot/R0/Target/{tid1}")}]))
            });
            let (t2, b2, tid2, did2) = (t.clone(), bar.clone(), tid.clone(), did.clone());
            let h2 = s.spawn(move || {
                b2.wait();
                t2.txn(json!([{"op": "insert", "path": format!("HotRoot/R0/Dep/{did2}"), "fields": {"target": tid2, "val": "race"}}]))
            });
            (h1.join().unwrap(), h2.join().unwrap())
        });
        let del = r_del.expect("delete target must commit");
        match r_ins {
            Ok(_) => assert_eq!(del["results"][0]["deleted"], 2, "round {round}: insert committed before delete, so delete must cascade to Dep"),
            Err(e) => {
                assert_eq!(e.status, 422, "round {round}: {}", e.detail);
                assert_eq!(del["results"][0]["deleted"], 1, "round {round}");
            }
        }
        assert_eq!(t.run("GET", &format!("/v1/aggregates/HotRoot/R0/Target/{tid}"), Value::Null).unwrap_err().status, 404);
        assert_eq!(t.run("GET", &format!("/v1/aggregates/HotRoot/R0/Dep/{did}"), Value::Null).unwrap_err().status, 404, "round {round}: orphan Dep survived!");
    }
}

#[test]
fn d_subtree_cascade_delete_aborts_concurrent_child_update() {
    let t = setup("d-sub");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Target/t1", json!({"fields": {"val": "t"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Dep/d1", json!({"fields": {"target": "t1", "val": "d"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Dep/d1/Leaf/s1", json!({"fields": {"val": "leaf"}}));
    let vl = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/Dep/d1/Leaf/s1", Value::Null));

    // T1 deletes Dep/d1 -> subtree cascade deletes Leaf/s1.
    let r1 = t.txn(json!([{"op": "delete", "path": "HotRoot/R0/Dep/d1"}])).unwrap();
    assert_eq!(r1["results"][0]["deleted"], 2);

    // T2's guarded update on Leaf/s1 must abort with 412.
    let e2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/Dep/d1/Leaf/s1", "since": vl},
            {"op": "update", "path": "HotRoot/R0/Dep/d1/Leaf/s1", "fields": {"val": "stale"}},
        ]))
        .unwrap_err();
    assert_eq!(e2.status, 412, "{}", e2.detail);
    assert_eq!(t.run("GET", "/v1/aggregates/HotRoot/R0/Dep/d1/Leaf/s1", Value::Null).unwrap_err().status, 404);
}

#[test]
fn d_cascade_delete_does_not_block_unrelated_sibling_branch() {
    let t = setup("d-indep");
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Target/t1", json!({"fields": {"val": "t"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Dep/d1", json!({"fields": {"target": "t1", "val": "d"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/Dep/d1/Leaf/s1", json!({"fields": {"val": "leaf"}}));
    t.ok("POST", "/v1/aggregates/HotRoot/R0/BranchA/k0", json!({"fields": {"val": "a0"}}));
    let va = ver(&t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null));

    // T1 deletes Target/t1 (cascading into Dep/d1 and Dep/d1/Leaf/s1: 3 nodes).
    let r1 = t.txn(json!([{"op": "delete", "path": "HotRoot/R0/Target/t1"}])).unwrap();
    assert_eq!(r1["results"][0]["deleted"], 3);

    // T2 updates unrelated BranchA/k0 from before T1: must succeed without conflict.
    let r2 = t
        .txn(json!([
            {"op": "unchanged", "path": "HotRoot/R0/BranchA/k0", "since": va},
            {"op": "update", "path": "HotRoot/R0/BranchA/k0", "fields": {"val": "a1"}},
        ]))
        .unwrap();
    assert_eq!(r2["attempts"], 1);
    assert_eq!(t.ok("GET", "/v1/aggregates/HotRoot/R0/BranchA/k0", Value::Null)["fields"]["val"], "a1");
}
