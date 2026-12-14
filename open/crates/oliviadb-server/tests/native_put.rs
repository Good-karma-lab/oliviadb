// SPDX-License-Identifier: Apache-2.0
//! `PUT /v1/aggregates/<path>` (OliviaDB/oliviadb#115): the node's value, an insert when the node
//! does not exist and an update when it does, as the `put` operation of `POST /v1/txn`
//! (`docs/network-api.md`, "Writes").

mod common;

use common::T;
use serde_json::{Value, json};

#[test]
fn put_inserts_a_new_node_and_updates_an_existing_one() {
    let t = T::new("httpput");
    let fields = |bal: &str| json!({"fields": {"balance": bal, "next_seq": 0, "status": "open", "owner": "Ada Lovelace", "peer": ""}});
    let first = t.ok("PUT", "/v1/aggregates/Account/P1", fields("1.00"));
    assert_eq!((first["op"].clone(), first["path"].clone()), (json!("insert"), json!("Account/P1")), "{first}");
    // The update is under the profile's update grant: the teller may not change the owner.
    let again = t.ok("PUT", "/v1/aggregates/Account/P1", json!({"fields": {"balance": "2.00"}}));
    assert_eq!(again["op"], "update", "{again}");
    assert_eq!(t.ok("GET", "/v1/aggregates/Account/P1", Value::Null)["fields"]["balance"], "2.00");
    // A put on a path with no node that the fields do not fit is refused like an insert.
    let e = t.run("PUT", "/v1/aggregates/Account/P2", json!({"fields": {"balance": "1.00"}})).unwrap_err();
    assert_eq!(e.status, 422, "{}", e.detail);
}
