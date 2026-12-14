// SPDX-License-Identifier: Apache-2.0
//! Release smoke (0.5.0, #114): typed sum, min and max in Rust against the release image,
//! including wide i128 sums, multi-page exact decimals, empty listings (None, not zero),
//! and a masked field returning 403.
use ledger_app::*;
use oliviadb::native::{Native, TlsOptions};

fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"))
}

fn check(cond: bool, what: &str) {
    if !cond {
        println!("FAIL rust aggregates: {what}");
        std::process::exit(1);
    }
    println!("ok   rust aggregates: {what}");
}

fn main() {
    let id = env("SMOKE_ID") + "RS";
    let empty = format!("{id}-E");
    let addr = format!("{}:{}", env("OLIVIADB_NATIVE_HOST"), env("OLIVIADB_NATIVE_PORT"));
    let tls = TlsOptions { ca_file: Some(env("OLIVIADB_CA_FILE").into()), server_name: None };
    let db = Db::new(Native::connect_tls(&addr, &tls, "token", &env("OLIVIADB_KEY")).unwrap());

    db.insert(Ledger::all(), NewLedger { id: id.clone(), name: "Rust ledger".into() }).send().unwrap();
    db.insert(Ledger::all(), NewLedger { id: empty.clone(), name: "Empty ledger".into() }).send().unwrap();

    let rows: &[(i32, i32, &str, &str, &str)] = &[
        (1, 5, "12.50", "beta", "99.00"),
        (2, -3, "-2.25", "alpha", "88.00"),
        (3, 2_000_000_000, "1000.00", "delta", "77.00"),
        (4, 1_000_000_000, "0.75", "gamma", "66.00"),
    ];
    for &(seq, qty, amt, lbl, sec) in rows {
        db.insert(
            Ledger::key(&id).items(),
            NewItem {
                seq,
                qty,
                amount: amt.parse().unwrap(),
                label: lbl.into(),
                secret: sec.parse().unwrap(),
            },
        )
        .send()
        .unwrap();
    }

    let expected_qty_sum: i128 = rows.iter().map(|r| i128::from(r.1)).sum();
    let expected_qty_min: i32 = rows.iter().map(|r| r.1).min().unwrap();
    let expected_qty_max: i32 = rows.iter().map(|r| r.1).max().unwrap();
    let expected_amt_sum: Decimal = "1011.00".parse().unwrap();
    let expected_amt_min: Decimal = "-2.25".parse().unwrap();
    let expected_amt_max: Decimal = "1000.00".parse().unwrap();
    let expected_lbl_min = rows.iter().map(|r| r.3).min().unwrap().to_string();
    let expected_lbl_max = rows.iter().map(|r| r.3).max().unwrap().to_string();

    let items = || db.list(Ledger::key(&id).items());
    check(items().sum(ItemFields::qty()).unwrap() == Some(expected_qty_sum), &format!("sum(qty) == {expected_qty_sum}"));
    check(items().limit(1).sum(ItemFields::qty()).unwrap() == Some(expected_qty_sum), "multi-page sum(qty) exact");
    check(items().limit(1).min(ItemFields::qty()).unwrap() == Some(expected_qty_min), &format!("min(qty) == {expected_qty_min}"));
    check(items().max(ItemFields::qty()).unwrap() == Some(expected_qty_max), &format!("max(qty) == {expected_qty_max}"));

    check(items().sum(ItemFields::amount()).unwrap() == Some(expected_amt_sum), "sum(amount) == 1011.00");
    check(items().limit(1).sum(ItemFields::amount()).unwrap() == Some(expected_amt_sum), "multi-page sum(amount) exact");
    check(items().min(ItemFields::amount()).unwrap() == Some(expected_amt_min), "min(amount) == -2.25");
    check(items().max(ItemFields::amount()).unwrap() == Some(expected_amt_max), "max(amount) == 1000.00");

    check(items().min(ItemFields::label()).unwrap() == Some(expected_lbl_min.clone()), &format!("min(label) == {expected_lbl_min}"));
    check(items().max(ItemFields::label()).unwrap() == Some(expected_lbl_max.clone()), &format!("max(label) == {expected_lbl_max}"));

    check(db.list(Ledger::key(&empty).items()).sum(ItemFields::amount()).unwrap().is_none(), "empty sum(amount) is None");
    check(db.list(Ledger::key(&empty).items()).min(ItemFields::qty()).unwrap().is_none(), "empty min(qty) is None");

    // A hand-built handle for a masked field must be refused with 403.
    let secret: Field<Item, Decimal> = Field::new("secret");
    check(items().sum(secret).unwrap_err().status() == Some(403), "masked field sum -> 403");
    check(items().min(secret).unwrap_err().status() == Some(403), "masked field min -> 403");
    println!("PASS rust aggregates");
}
