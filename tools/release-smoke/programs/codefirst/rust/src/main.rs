// SPDX-License-Identifier: Apache-2.0
// Code-first schema of the release smoke (docs/code-first.md, Rust): the model whose emitted
// text must equal model.olv; `cli::run` is the command the page shows (`emit --out FILE`).
use oliviadb::schema::{Index, Schema};

#[derive(oliviadb::Node)]
#[olv(aggregate)]
#[allow(dead_code)]
struct Customer {
    #[olv(key, ty = "string(12)")]
    id: String,
    #[olv(field = 1, ty = "string(80)", label = "Full name")]
    name: String,
    #[olv(field = 2, ty = "date")]
    joined: String,
}

#[derive(oliviadb::Node)]
#[olv(child, parent = Customer, unique)]
#[allow(dead_code)]
struct Account {
    #[olv(key, ty = "string(20)")]
    number: String,
    #[olv(field = 1, ty = "string(3)")]
    currency: String,
    #[olv(field = 2, ty = "decimal(18,2)")]
    balance: String,
}

fn main() {
    let schema = Schema::new("codefirst", 1)
        .node::<Customer>()
        .node::<Account>()
        .index(Index::new::<Customer>("customer_by_name", &["name"]));
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(oliviadb::schema::cli::run(&schema, &args));
}
