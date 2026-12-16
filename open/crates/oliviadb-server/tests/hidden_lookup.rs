// SPDX-License-Identifier: Apache-2.0
//! What an index lookup, a transaction precondition and a change stream tell a caller whose
//! profile hides records (`rows`) or fields (`mask`, `except`): nothing the other routes do not
//! (a record `rows` hide is answered 404 by a read, a field the profile does not show is
//! refused 403 by `where` and `check`). Expected answers follow from docs/network-api.md and
//! docs/guide-agent-access.md ("Test that a masked field never leaks"), not from a run.

mod common;

use common::T;
use serde_json::{Value, json};

const SCHEMA: &str = r#"schema h version 1
aggregate Customer {
  key id: string(4)
  1 name: string(20)
  2 branch: string(4)
  3 tax_id: string(12)
  4 secret: string(20)
}
index by_name on Customer(name)
index by_tax on Customer(tax_id)
index by_secret on Customer(secret)
profile analyst for service "svc" {
  rows Customer where branch = $user.branch
  get Customer/{id} except Customer.secret
  insert Customer
  update Customer/{id}
  mask Customer.tax_id partial(4)
  lookup by_name -> Customer
  lookup by_tax -> Customer
  lookup by_secret -> Customer
}
"#;

fn as_branch(t: &mut T, branch: &str) {
    t.caller.attrs.insert("branch".into(), branch.into());
}

/// Three customers, two of them in branch B2; the caller is left in `branch`.
fn setup(name: &str, branch: &str) -> T {
    let mut t = T::with_schema(name, SCHEMA);
    for (id, nm, br) in [("C1", "Alice Smith", "B1"), ("C2", "Bob K", "B2"), ("C3", "Bobby", "B2")] {
        as_branch(&mut t, br);
        t.ok("POST", &format!("/v1/aggregates/Customer/{id}"), json!({"fields": {"name": nm, "branch": br, "tax_id": "123456789012", "secret": "TOPSECRET"}}));
    }
    as_branch(&mut t, branch);
    t
}

fn look(t: &T, q: &str) -> Result<Value, oliviadb_server::Problem> {
    t.run("GET", &format!("/v1/lookup/{q}"), Value::Null)
}

#[test]
fn a_lookup_of_a_field_the_profile_does_not_show_is_refused() {
    let t = setup("hl-fields", "B1");
    // As `where` and `check` answer: 403, whether the value matches or not.
    for q in ["by_secret?key=TOPSECRET", "by_secret?key=WRONG", "by_tax?key=123456789012", "by_tax?key=000000000000", "by_secret?prefix=TOP&count=true"] {
        let e = look(&t, q).unwrap_err();
        assert_eq!(e.status, 403, "{q}: {}", e.detail);
    }
    // A field it shows is found, and only in its own rows.
    let v = look(&t, "by_name?key=Alice%20Smith").unwrap();
    assert_eq!(v["results"].as_array().unwrap().len(), 1, "{v}");
}

#[test]
fn a_lookup_count_and_cursor_tell_nothing_of_hidden_records() {
    let t = setup("hl-count", "B1");
    // The two answers of a prefix that matches only a hidden record, and of one that matches
    // nothing, are the same, including `scanned`.
    let hidden = look(&t, "by_name?prefix=Bob&count=true").unwrap();
    let none = look(&t, "by_name?prefix=Zz&count=true").unwrap();
    assert_eq!(hidden["count"], 0);
    assert_eq!(hidden["scanned"], none["scanned"], "{hidden} {none}");
    assert_eq!(hidden["next"], none["next"], "{hidden} {none}");
    // A page of one that stops on a hidden record does not give its position as the `next`:
    // not a cursor that holds the indexed value in the clear.
    for limit in ["1", "2"] {
        let v = look(&t, &format!("by_name?prefix=Bob&limit={limit}&count=true")).unwrap();
        assert_eq!(v["next"], Value::Null, "{v}");
        let v = look(&t, &format!("by_name?prefix=Bob&limit={limit}")).unwrap();
        assert_eq!(v["results"], json!([]), "{v}");
        assert!(v.get("next").is_none_or(Value::is_null), "{v}");
    }
}

#[test]
fn a_visible_page_continues_with_its_next() {
    let mut t = T::with_schema("hl-pages", SCHEMA);
    as_branch(&mut t, "B1");
    for i in 0..5 {
        t.ok("POST", &format!("/v1/aggregates/Customer/C{i}"), json!({"fields": {"name": format!("N{i}"), "branch": "B1", "tax_id": "1", "secret": "s"}}));
    }
    let mut seen = vec![];
    let mut after = String::new();
    loop {
        let v = look(&t, &format!("by_name?limit=2&after={after}")).unwrap();
        seen.extend(v["results"].as_array().unwrap().iter().map(|r| r["record"].as_str().unwrap().to_string()));
        match v["next"].as_str() {
            Some(n) => after = n.to_string(),
            None => break,
        }
    }
    assert_eq!(seen, ["Customer/C0", "Customer/C1", "Customer/C2", "Customer/C3", "Customer/C4"]);
    // A count over the same range, by pages of two hits.
    let v = look(&t, "by_name?limit=2&count=true").unwrap();
    assert_eq!((v["count"].clone(), v["scanned"].clone()), (json!(2), json!(2)), "{v}");
}

#[test]
fn unchanged_on_a_hidden_record_answers_as_on_a_record_that_is_not_there() {
    let mut t = setup("hl-unchanged", "B1");
    let v = t.ok("GET", "/v1/aggregates/Customer/C1", Value::Null)["version"].clone();
    // Another branch's record changes after `v`: it is hidden, so nothing about it is told.
    as_branch(&mut t, "B2");
    t.ok("PATCH", "/v1/aggregates/Customer/C2", json!({"fields": {"name": "Bob L"}}));
    as_branch(&mut t, "B1");
    let since = |p: &str| t.txn(json!([{"op": "unchanged", "path": p, "since": v}]));
    let hidden = since("Customer/C2");
    let missing = since("Customer/C9");
    assert_eq!(hidden.is_ok(), missing.is_ok(), "{:?} {:?}", hidden.as_ref().err().map(|e| e.status), missing.as_ref().err().map(|e| e.status));
    assert!(hidden.is_ok());
    // The caller's own record: unchanged while it is, and refused once it changed.
    since("Customer/C1").unwrap();
    t.ok("PATCH", "/v1/aggregates/Customer/C1", json!({"fields": {"name": "Alice Jones"}}));
    assert_eq!(since("Customer/C1").unwrap_err().status, 412);
    // A caller with no branch sees no record at all: every record answers as a missing one.
    let mut none = setup("hl-unchanged-none", "B1");
    let v = none.ok("GET", "/v1/aggregates/Customer/C1", Value::Null)["version"].clone();
    as_branch(&mut none, "");
    for p in ["Customer/C1", "Customer/C2", "Customer/C9"] {
        none.txn(json!([{"op": "unchanged", "path": p, "since": v}])).unwrap();
    }
}
