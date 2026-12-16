// SPDX-License-Identifier: Apache-2.0
//! Wildcards in the typed clients (OliviaDB/oliviadb#311, #345): every generated client has a
//! pattern type for each node type, a path with `*` for the key of any level, reached from the
//! root (`Customer.any()`), from a listing (`customer.accounts().any()`) and from another
//! pattern (`Customer.any().accounts().any().postings()`). Only a watch takes one: the pattern
//! types carry none of the get, update and delete members, so those calls do not type-check, and
//! the key `"*"` of a typed path is never turned into a wildcard.

use oliviadb_schema::codegen::{Lang, dsl};

fn bank() -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../spec/schema/examples/bank.olv");
    std::fs::read_to_string(p).unwrap()
}

fn generate(lang: Lang) -> String {
    let sc = oliviadb_schema::load(&bank()).unwrap();
    let opts = dsl::DslOptions { package: Some("gen.bank".into()), ..Default::default() };
    dsl::generate(&sc, lang, &opts).unwrap().into_iter().map(|(name, text)| format!("//// {name}\n{text}")).collect::<Vec<_>>().join("\n")
}

#[test]
fn rust_has_patterns_below_the_root_that_only_a_watch_takes() {
    let g = generate(Lang::Rust);
    assert!(g.contains("pub fn any() -> CustomerPattern"), "the root's any() is a pattern, not a CustomerPath");
    assert!(g.contains("pub struct AccountPattern(Path);") && g.contains("pub struct AccountPatternColl(Path);"));
    assert!(g.contains("impl AccountPatternColl {") && g.contains("pub fn any(&self) -> AccountPattern"));
    assert!(g.contains("impl AccountColl {"), "a listing under a concrete parent also names a wildcard");
    assert!(g.contains("impl CanWatch for CustomerPattern"), "the watched type's pattern is watchable");
    assert!(!g.contains("impl CanDelete for CustomerPattern") && !g.contains("impl CanUpdate for CustomerPattern"));
}

#[test]
fn java_has_patterns_below_the_root_that_only_a_watch_takes() {
    let g = generate(Lang::Java);
    assert!(g.contains("public static CustomerPattern any()"));
    assert!(g.contains("public record AccountPattern(Path path)") && g.contains("public record AccountPatternColl(Path path)"));
    assert!(g.contains("public AccountPattern any()"));
    assert!(g.contains("public record CustomerPattern(Path path) implements CanWatch<CustomerChange>"));
    assert!(!g.contains("AccountPattern(Path path) implements NodePath"));
}

#[test]
fn typescript_has_patterns_below_the_root_that_only_a_watch_takes() {
    let g = generate(Lang::Ts);
    assert!(g.contains("any(): CustomerPattern {"));
    assert!(g.contains("export class AccountPattern {") && g.contains("export class AccountPatternColl {"));
    assert!(g.contains("any(): AccountPattern {"));
    assert!(!g.contains("class AccountPattern extends"), "a pattern is no NodePath, so no operation brand");
}

#[test]
fn python_has_patterns_below_the_root_that_only_a_watch_takes() {
    let g = generate(Lang::Python);
    assert!(g.contains("def any() -> CustomerPattern:"));
    assert!(g.contains("class AccountPattern(_d.Pattern") && g.contains("class AccountPatternColl(_d.Pattern"));
    assert!(g.contains("def any(self) -> AccountPattern:"));
    assert!(!g.contains("AccountPattern(_d.Deletable") && !g.contains("AccountPattern(_d.Updatable"));
}
