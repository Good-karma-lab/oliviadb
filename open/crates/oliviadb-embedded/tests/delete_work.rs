// SPDX-License-Identifier: Apache-2.0
//! Complexity regressions of the native aggregate API after mass deletes (issue #368, the
//! counterpart of the DL/I tests of `oliviadb-dli/tests/delete_work.rs`). Work is counted, not
//! timed: `iterator_work::visits()` is the number of committed keys and overlay entries the
//! iterators examine in this thread. Two kinds of bound, each checked at two sizes sixteen
//! times apart and generous: a request that does not cross the deleted entries (a get, a
//! lookup of a key nobody deleted, a first page) costs a constant; a walk over the live nodes
//! that steps over the deleted ones costs a constant per live node and per deleted node, so
//! the total is linear (a quadratic path, each request stepping over the same deleted entries
//! again, breaks it).

use oliviadb_core::iterator_work;
use oliviadb_embedded::{Embedded, Session};
use serde_json::{Value, json};

const SCHEMA: &str = r#"schema ledger version 1
aggregate Customer {
  key id: string(8)
  1 name: string(20)
  child Account [number: string(8)] unique {
    1 tag: string(8)
  }
}
index acct_by_tag on Customer/Account(tag)
profile teller for service "svc" {
  txn scope cross max 200 records
  get Customer/{id}
  insert Customer
  delete Customer/{id}
  list Customer limit 100
  get Customer/{id}/Account/{n}
  insert Customer/{id}/Account
  delete Customer/{id}/Account/{n}
  list Customer/{id}/Account limit 100
  lookup acct_by_tag -> Customer
}
"#;

fn cust(i: usize) -> String {
    format!("C{i:07}")
}

fn visits<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = iterator_work::visits();
    let v = f();
    (v, iterator_work::visits() - before)
}

fn ops(s: &Session, ops: Vec<Value>) {
    for chunk in ops.chunks(100) {
        s.txn(chunk.to_vec()).unwrap_or_else(|p| panic!("{} {}", p.status, p.detail));
    }
}

/// Every key of a listing, following `next`; returns the keys, the visits of the whole walk and
/// of its first page.
fn walk(s: &Session, path: &str) -> (Vec<String>, usize, usize) {
    let (mut keys, mut total, mut first, mut after) = (vec![], 0, 0, String::new());
    loop {
        let q = if after.is_empty() { format!("{path}?limit=50") } else { format!("{path}?limit=50&after={after}") };
        let (page, v) = visits(|| s.get(&q).unwrap());
        if total == 0 {
            first = v;
        }
        total += v;
        let items = page["items"].as_array().or_else(|| page["nodes"].as_array()).unwrap_or_else(|| panic!("no page in {page}"));
        keys.extend(items.iter().map(|n| n["path"].as_str().unwrap_or_else(|| panic!("no path in {n}")).to_string()));
        match page["next"].as_str() {
            Some(n) => after = n.to_string(),
            None => return (keys, total, first),
        }
    }
}

/// What a scenario cost, in iterator visits.
#[derive(Debug)]
struct Cost {
    get: usize,
    lookup: usize,
    hits: usize,
    first_page: usize,
    walk: usize,
    live: usize,
    deleted: usize,
}

/// `n` customers with three accounts each (tags shared by ten customers), then a key range of
/// customers (the middle three quarters) deleted, then: a get of the first live customer after
/// the gap, a lookup of a tag only live customers have, the first page of the listing (before
/// the gap) and the walk of the whole listing.
fn range_delete(n: usize) -> Cost {
    let e = Embedded::open(SCHEMA).unwrap();
    let s = e.fresh_tenant("svc");
    let mut load = vec![];
    for i in 0..n {
        load.push(json!({"op":"insert","path":format!("Customer/{}", cust(i)),"fields":{"name":"n"}}));
        for a in 0..3 {
            let tag = if i < n / 8 { format!("keep{}", i % 10) } else { format!("t{}", i % 10) };
            load.push(json!({"op":"insert","path":format!("Customer/{}/Account/A{a}", cust(i)),"fields":{"tag":tag}}));
        }
    }
    // Accounts are written with their customer: one transaction per customer is not needed
    // under `txn scope cross`.
    ops(&s, load);
    let (lo, hi) = (n / 8, n - n / 8);
    let mut del = vec![];
    for i in lo..hi {
        for a in 0..3 {
            del.push(json!({"op":"delete","path":format!("Customer/{}/Account/A{a}", cust(i))}));
        }
        del.push(json!({"op":"delete","path":format!("Customer/{}", cust(i))}));
    }
    ops(&s, del);
    let (got, get_v) = visits(|| s.get(&format!("/v1/aggregates/Customer/{}", cust(hi))).unwrap());
    assert_eq!(got["key"]["id"], cust(hi).as_str(), "{got}");
    let (hits, lookup_v) = visits(|| s.get("/v1/lookup/acct_by_tag?key=keep3").unwrap());
    let hits = hits["results"].as_array().map_or(0, Vec::len);
    assert_eq!(hits, 3 * (0..n / 8).filter(|i| i % 10 == 3).count());
    // The first page of a listing, entirely before the gap.
    let (page, first_v) = visits(|| s.get("/v1/aggregates/Customer?limit=5").unwrap());
    assert_eq!(page["items"].as_array().or_else(|| page["nodes"].as_array()).map(Vec::len), Some(5), "{page}");
    let (keys, walk_v, _) = walk(&s, "/v1/aggregates/Customer");
    assert_eq!(keys.len(), n - (hi - lo));
    assert!(keys.windows(2).all(|w| w[0] < w[1]));
    Cost { get: get_v, lookup: lookup_v, hits, first_page: first_v, walk: walk_v, live: n - (hi - lo), deleted: hi - lo }
}

#[test]
fn listing_and_looking_up_after_a_deleted_range_cost_a_constant_per_request_and_a_linear_walk() {
    let (small, large) = (range_delete(64), range_delete(1024));
    eprintln!("native range: {small:?} / {large:?}");
    for (name, c) in [("small", &small), ("large", &large)] {
        assert!(c.get <= 64 && c.first_page <= 64, "{name}: get {} first page {} (bound 64)", c.get, c.first_page);
        assert!(c.lookup <= 8 * c.hits + 32, "{name}: lookup visited {} keys for {} hits", c.lookup, c.hits);
        // About 3 per live node and per deleted node; the bound has room for 10 each.
        assert!(c.walk <= 10 * (c.live + c.deleted) + 100, "{name}: the walk visited {} keys for {} live and {} deleted nodes", c.walk, c.live, c.deleted);
    }
}

/// One customer with `n` accounts (tag `old` on all but the last three, `new` on those), all
/// but the last three deleted: the listing of the accounts, a get of the last one and the lookups
/// of both tags.
fn twins_delete(n: usize) -> (Cost, usize) {
    let e = Embedded::open(SCHEMA).unwrap();
    let s = e.fresh_tenant("svc");
    ops(&s, vec![json!({"op":"insert","path":"Customer/C0000000","fields":{"name":"n"}})]);
    let load = (0..n)
        .map(|a| {
            let tag = if a < n - 3 { "old" } else { "new" };
            json!({"op":"insert","path":format!("Customer/C0000000/Account/A{a:05}"),"fields":{"tag":tag}})
        })
        .collect();
    ops(&s, load);
    ops(&s, (0..n - 3).map(|a| json!({"op":"delete","path":format!("Customer/C0000000/Account/A{a:05}")})).collect());
    let (got, get_v) = visits(|| s.get(&format!("/v1/aggregates/Customer/C0000000/Account/A{:05}", n - 1)).unwrap());
    assert_eq!(got["fields"]["tag"], "new");
    let (new, new_v) = visits(|| s.get("/v1/lookup/acct_by_tag?key=new").unwrap());
    assert_eq!(new["results"].as_array().map(Vec::len), Some(3));
    let (old, old_v) = visits(|| s.get("/v1/lookup/acct_by_tag?key=old").unwrap());
    assert_eq!(old["results"].as_array().map(Vec::len), Some(0), "{old}");
    let (keys, walk_v, _) = walk(&s, "/v1/aggregates/Customer/C0000000/Account");
    assert_eq!(keys.len(), 3);
    (Cost { get: get_v, lookup: new_v, hits: 3, first_page: 0, walk: walk_v, live: 3, deleted: n - 3 }, old_v)
}

#[test]
fn after_deleting_most_twins_a_get_a_lookup_and_a_listing_cost_what_the_live_ones_cost() {
    let (small, large) = (twins_delete(64), twins_delete(1024));
    eprintln!("native twins: {small:?} / {large:?}");
    for (name, (c, old)) in [("small", &small), ("large", &large)] {
        assert!(c.get <= 64, "{name}: get {}", c.get);
        // The lookup of a tag whose entries are still there, and of a tag whose entries were
        // all deleted (one walk over them, once), are linear in the entries, not quadratic.
        assert!(c.lookup <= 8 * c.hits + 32, "{name}: lookup of the live tag visited {} keys", c.lookup);
        assert!(*old <= 10 * c.deleted + 100, "{name}: lookup of the deleted tag visited {old} keys for {} deleted", c.deleted);
        assert!(c.walk <= 10 * (c.live + c.deleted) + 100, "{name}: the listing visited {} keys for {} deleted nodes", c.walk, c.deleted);
    }
}

/// Delete every customer, then load again: a get, and a listing of the accounts, after each
/// insert of a customer with its accounts. The reload costs a constant per request.
fn reload(n: usize) -> (usize, usize) {
    let e = Embedded::open(SCHEMA).unwrap();
    let s = e.fresh_tenant("svc");
    let load = |s: &Session, visits_of: &mut usize, requests: &mut usize| {
        for i in 0..n {
            let mut batch = vec![json!({"op":"insert","path":format!("Customer/{}", cust(i)),"fields":{"name":"n"}})];
            batch.extend((0..3).map(|a| json!({"op":"insert","path":format!("Customer/{}/Account/A{a}", cust(i)),"fields":{"tag":"t"}})));
            ops(s, batch);
            let (_, v) = visits(|| s.get(&format!("/v1/aggregates/Customer/{}", cust(i))).unwrap());
            let (page, w) = visits(|| s.get(&format!("/v1/aggregates/Customer/{}/Account?limit=50", cust(i))).unwrap());
            assert_eq!(page["items"].as_array().or_else(|| page["nodes"].as_array()).map(Vec::len), Some(3), "{page}");
            *visits_of += v + w;
            *requests += 2;
        }
    };
    let (mut v, mut r) = (0, 0);
    load(&s, &mut v, &mut r);
    ops(
        &s,
        (0..n)
            .flat_map(|i| (0..3).map(move |a| (i, Some(a))).chain([(i, None)]))
            .map(|(i, a)| match a {
                Some(a) => json!({"op":"delete","path":format!("Customer/{}/Account/A{a}", cust(i))}),
                None => json!({"op":"delete","path":format!("Customer/{}", cust(i))}),
            })
            .collect(),
    );
    let (mut v2, mut r2) = (0, 0);
    load(&s, &mut v2, &mut r2);
    (v2, r2)
}

#[test]
fn reloading_after_deleting_every_customer_costs_a_constant_per_request() {
    let (small, large) = (reload(64), reload(1024));
    eprintln!("native reload: {small:?} / {large:?}");
    for (name, (v, r)) in [("small", small), ("large", large)] {
        assert!(v <= 8 * r + 64, "{name}: {v} visits for {r} requests");
    }
    assert!(large.0 * small.1 <= 4 * small.0.max(1) * large.1, "visits per request grew from {}/{} to {}/{}", small.0, small.1, large.0, large.1);
}
