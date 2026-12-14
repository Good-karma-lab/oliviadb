// SPDX-License-Identifier: Apache-2.0
//! The `.olv` language: canonical JSON derived by hand from spec/schema.md 3 and the
//! JSON Schema, round trips through the formatter and JSON, errors with positions.

use oliviadb_core::json::Json;
use oliviadb_schema::{canon, fmt, load, parse};

fn bank() -> String {
    std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../../spec/schema/examples/bank.olv")).unwrap()
}

fn errs(src: &str) -> Vec<String> {
    load(src).unwrap_err().iter().map(|d| d.to_string()).collect()
}

#[test]
fn canonical_json_by_hand() {
    let src = "schema s version 2
aggregate A root R {
  key k: bytes(4) format 1
  1 f: string(3)
  child C ordered {
    2 g: int16 pii
  }
}
profile p for program \"PGM1\" {
  mode observe
  consistency follower
  get A/{k}
}
";
    // Written from the rules (keys sorted, options and empty lists left out), not from
    // the code's output.
    let want = concat!(
        r#"{"aggregates":[{"name":"A","root":{"children":[{"fields":[{"name":"g","number":2,"pii":"personal","type":"int16"}],"#,
        r#""key_format":1,"name":"C","twins":"ordered"}],"fields":[{"name":"f","number":1,"type":"string(3)"}],"#,
        r#""key":[{"name":"k","type":"bytes(4)"}],"key_format":1,"name":"R","twins":"unique"}}],"name":"s","#,
        r#""profiles":[{"consistency":{"level":"follower"},"grants":[{"path":"A/{k}","verb":"get"}],"mode":"observe","name":"p","#,
        r#""principal":{"id":"PGM1","kind":"program"},"txn_scope":"aggregate"}],"version":2}"#
    );
    let sc = load(src).unwrap();
    assert_eq!(canon::canonical(&sc), want);
    assert_eq!(canon::parse_json(want).unwrap(), sc);
}

#[test]
fn bank_round_trips() {
    let sc = load(&bank()).unwrap_or_else(|e| panic!("{}", oliviadb_schema::report("bank.olv", &e)));
    assert_eq!(sc.aggregates.len(), 2);
    assert_eq!(sc.profiles.len(), 3);
    let text = fmt::format(&sc);
    let again = parse::parse(&text).unwrap();
    assert_eq!(again, sc, "{text}");
    assert_eq!(fmt::format(&again), text, "the formatter is idempotent");
    let j = canon::canonical(&sc);
    assert_eq!(canon::parse_json(&j).unwrap(), sc);
    // The JSON form loads like the text.
    assert_eq!(load(&j).unwrap(), sc);
    // Selected facts read off the example.
    let txn = sc.node("Customer/Account/Txn").unwrap();
    assert_eq!(txn.key.len(), 2);
    assert!(txn.key[0].desc);
    assert_eq!(txn.twins, oliviadb_schema::ir::Twins::Duplicate);
    let kyc = sc.profile("kyc_agent").unwrap();
    assert_eq!(kyc.consistency.level, oliviadb_schema::ir::Level::Follower { max_lag_ms: Some(1000) });
    assert!(kyc.consistency.as_of);
    assert_eq!(kyc.pii_masked, vec!["*"]);
}

#[test]
fn engine_schema_of_an_aggregate() {
    let sc = load(&bank()).unwrap();
    let c = oliviadb_schema::core::core_schema(sc.aggregate("Customer").unwrap(), 0).unwrap();
    let names: Vec<&str> = c.types.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Customer", "Account", "Txn", "Card", "Note"]);
    // Pre-order codes 0x0100 * (i + 1) (spec/path-keys.md).
    assert_eq!(c.types.iter().map(|t| t.code).collect::<Vec<_>>(), [0x100, 0x200, 0x300, 0x400, 0x500]);
    assert_eq!(c.types[2].parent, Some(1));
    assert_eq!(c.types[2].key_format(), 2);
    assert_eq!(c.types[2].parts.len(), 2);
    assert!(c.types[2].parts[0].desc);
    assert_eq!(c.types[4].key_format(), 1);
    assert_eq!(c.types[4].key_len, 0);
}

#[test]
fn syntax_errors_name_line_and_column() {
    let e = errs("schema s version 1\naggregate A {\n  key k string(3)\n}\n");
    assert_eq!(e, ["3:9: expected ':', found \"string\""]);
    let e = errs("schema s version 1\naggregate A {\n  1 f: strin(3)\n}\n");
    assert!(e[0].starts_with("3:8: unknown type \"strin\""), "{e:?}");
    let e = errs("schema s version 1\nprofile p for service \"x {\n}\n");
    assert_eq!(e, ["2:23: unterminated string (a line ends inside it)"]);
    let e = errs("schema s version 1\naggregate A {\n  key k: string(3)\n  1 kind: string(1)\n  variant on knd { \"A\" { 2 x: date } }\n}\n");
    assert_eq!(e, ["5:14: variant on knd: no field knd declared before it in A"]);
    // A discriminator value in two cases is reported where the second case writes it (#129).
    let e = errs(
        "schema s version 1\naggregate A {\n  key k: string(3)\n  1 kind: string(1)\n  variant on kind {\n    \"A\" { 2 x: date }\n    \"B\", \"A\" { 3 y: date }\n  }\n}\n",
    );
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].starts_with("7:10: A: discriminator value \"A\" in two cases"), "{e:?}");
    let e = errs("schema s version 1\naggregate A {\n  key k: string(3)\n  child B [x: int32] ordered {}\n}\n");
    assert!(e[0].starts_with("4:22: ordered: a keyed type"), "{e:?}");
    let e = errs("aggregate A { key k: string(3) }\nschema s version 1\n");
    assert_eq!(e, ["2:1: the schema line must come first"]);
}

#[test]
fn checks_name_the_declaration() {
    let src = "schema s version 1
aggregate A {
  key k: string(3)
  1 f: string(2)
  child B [x: int32] unique {
    1 y: string(1)
    2 y: date
  }
}
profile p for service \"svc\" {
  get A/{k} fields(f)
  get A/{k}/C/{c}
  list A/{k}/B by y
  update A/{k}/B
  rows A where nope = \"1\"
  mask A.g redact
  txn scope cross
}
";
    let e = errs(src);
    let want = [
        "7:5: B: two fields named y",
        "12:3: profile p: get A/{k}/C/{c}: A has no child type C",
        "14:3: profile p: update A/{k}/B: update names one node: end the path with a key ({name} or *)",
        "15:3: profile p: rows on A: A has no field nope",
        "16:3: profile p: mask A.g: A has no field g",
    ];
    for w in want {
        assert!(e.iter().any(|x| x == w), "missing {w:?} in {e:#?}");
    }
    // `list ... by y` parses (by belongs to range and search) and y is a field of B.
    assert_eq!(e.len(), want.len(), "{e:#?}");
}

/// `txn scope cross` (spec/schema.md 6.2, 7): services with `max` and `on`; agents only
/// through `propose`; programs without bounds.
#[test]
fn cross_scope_checks() {
    let head = "schema s version 1
aggregate A {
  key k: string(3)
  1 f: string(2)
}
aggregate B {
  key k: string(3)
}
";
    // A service: allowed, with its bounds, and the formatter keeps them.
    let ok = format!("{head}profile svc for service \"svc\" {{\n  txn scope cross max 4 records on (A, B)\n  update A/{{k}} fields(f)\n}}\n");
    let sc = load(&ok).unwrap_or_else(|e| panic!("{}", oliviadb_schema::report("ok", &e)));
    let p = &sc.profiles[0];
    assert_eq!((p.cross_aggregate, p.txn_max_records, p.txn_on.clone()), (true, Some(4), vec!["A".to_string(), "B".into()]));
    let text = fmt::format(&sc);
    assert!(text.contains("  txn scope cross max 4 records on (A, B)\n"), "{text}");
    assert_eq!(parse::parse(&text).unwrap(), sc);
    // Canonical JSON, written from the JSON Schema's members: txn_max_records, txn_on.
    let j = canon::canonical(&sc);
    assert!(j.contains(r#""txn_max_records":4,"txn_on":["A","B"],"txn_scope":"cross""#), "{j}");
    assert_eq!(canon::parse_json(&j).unwrap(), sc);
    let bad = j.replace(r#""txn_scope":"cross""#, r#""txn_scope":"aggregate""#);
    assert_eq!(canon::parse_json(&bad).unwrap_err(), "profiles[0](svc): txn_max_records and txn_on need txn_scope cross");
    // Without bounds: neither member.
    let sc = load(&format!("{head}profile svc for service \"svc\" {{\n  txn scope cross\n  update A/{{k}} fields(f)\n}}\n")).unwrap();
    assert_eq!((sc.profiles[0].txn_max_records, sc.profiles[0].txn_on.len()), (None, 0));
    assert!(!canon::canonical(&sc).contains("txn_max"));

    // An agent with a direct write: refused, naming propose.
    let e = errs(&format!("{head}profile ag for agent \"ag\" {{\n  txn scope cross\n  update A/{{k}} fields(f)\n}}\n"));
    assert_eq!(
        e,
        [
            "9:9: profile ag: an agent writes several records in one transaction only through propose: make `update A/{k}` a `propose update A/{k}`, or use txn scope aggregate"
        ]
    );
    // An agent with the scope and no propose grant (issue 129): the scope can never be used.
    let e = errs(&format!("{head}profile ag for agent \"ag\" {{\n  txn scope cross\n  get A/{{k}}\n}}\n"));
    assert_eq!(e, ["9:9: profile ag: txn scope cross is never used: an agent writes only through propose and this profile has no propose grant"]);
    // An agent whose writes are all proposed: allowed.
    load(&format!("{head}profile ag for agent \"ag\" {{\n  txn scope cross\n  get A/{{k}}\n  propose update A/{{k}} fields(f)\n}}\n")).unwrap();
    // A program: cross, but no bounds.
    let e = errs(&format!("{head}profile pg for program \"PGM\" {{\n  txn scope cross max 3 records\n  get A/{{k}}\n}}\n"));
    assert_eq!(e, ["9:9: profile pg: a program's transaction is its DL/I sync point; txn scope cross takes no max or on here"]);
    // `on` names aggregates, once each.
    let e = errs(&format!("{head}profile svc for service \"svc\" {{\n  txn scope cross on (A, C, A)\n  get A/{{k}}\n}}\n"));
    assert_eq!(e, ["9:9: profile svc: txn scope cross on (C): no aggregate of that name", "9:9: profile svc: txn scope cross on (A): named twice"]);
    // Syntax: max takes at least 2, then `records`; bounds only after cross.
    for (src, want) in [
        ("txn scope cross max 1 records", "10:3: txn scope cross max 1 records: at least 2 (one record is txn scope aggregate)"),
        ("txn scope cross max 3", "11:1: expected 'records'"),
        ("txn scope aggregate max 3 records", "10:23: unknown profile statement \"max\""),
    ] {
        let e = parse::parse(&format!("{head}profile svc for service \"svc\" {{\n  {src}\n}}\n")).unwrap_err();
        let got = format!("{}:{}: {}", e.line, e.col, e.msg);
        assert!(got.starts_with(want), "{src}: {got}");
    }
}

/// `approve proposals of` (spec/schema.md 6.3): a service or program approves the proposals of
/// agent profiles that have propose grants; round trips through the formatter and JSON.
#[test]
fn approve_proposals_checks() {
    let head = "schema s version 1
aggregate A {
  key k: string(3)
  1 f: string(2)
}
profile ag for agent \"ag\" {
  propose update A/{k}
}
profile ag2 for agent \"ag2\" {
  get A/{k}
}
";
    let ok = format!("{head}profile boss for service \"boss\" {{\n  approve proposals of ag\n  get A/{{k}}\n}}\n");
    let sc = load(&ok).unwrap_or_else(|e| panic!("{}", oliviadb_schema::report("ok", &e)));
    assert_eq!(sc.profiles[2].approves, ["ag"]);
    let text = fmt::format(&sc);
    assert!(text.contains("  approve proposals of ag\n"), "{text}");
    assert_eq!(parse::parse(&text).unwrap(), sc);
    let j = canon::canonical(&sc);
    assert!(j.contains(r#""approves":["ag"]"#), "{j}");
    assert_eq!(canon::parse_json(&j).unwrap(), sc);
    // Several, comma separated.
    let two = format!("{head}profile boss for service \"boss\" {{\n  approve proposals of ag, ag\n}}\n");
    assert_eq!(errs(&two), ["12:9: profile boss: approve proposals of ag: named twice"]);
    for (stmt, want) in [
        ("approve proposals of nobody", "profile boss: approve proposals of nobody: no profile of that name"),
        ("approve proposals of ag2", "profile boss: approve proposals of ag2: ag2 has no propose grant"),
        ("approve proposals of boss", "profile boss: approve proposals of boss: boss is not an agent profile"),
    ] {
        let e = errs(&format!("{head}profile boss for service \"boss\" {{\n  {stmt}\n}}\n"));
        assert_eq!(e.len(), 1, "{e:?}");
        assert!(e[0].ends_with(want), "{e:?}");
    }
    // An agent does not approve.
    let e = errs(&format!("{head}profile ag3 for agent \"ag3\" {{\n  approve proposals of ag\n}}\n"));
    assert!(e[0].ends_with("profile ag3: an agent does not approve proposals; `approve proposals of` is for a service profile"), "{e:?}");
    // A program may (a person's tool is a service; a program is not an agent).
    load(&format!("{head}profile pg for program \"PGM\" {{\n  approve proposals of ag\n  get A/{{k}}\n}}\n")).unwrap();
}

#[test]
fn json_refuses_unknown_members() {
    let e = canon::parse_json(r#"{"name":"s","version":1,"colour":"red"}"#).unwrap_err();
    assert_eq!(e, "schema: unknown member colour");
    let e = canon::parse_json(r#"{"name":"s","version":1,"aggregates":[{"name":"A","root":{"name":"A","key_format":3,"twins":"unique"}}]}"#).unwrap_err();
    assert_eq!(e, "aggregates[0](A).root(A).key_format: 3 (1 or 2)");
}

#[test]
fn names_that_need_quotes() {
    // IMS names with national characters are plain; other names are quoted.
    let src = "schema s version 1\naggregate `my db` root CUST#1 {\n  key `ims`: bytes(2) format 1\n  1 `a b`: string(1)\n}\n";
    let sc = load(src).unwrap();
    assert_eq!(sc.aggregates[0].name, "my db");
    assert_eq!(sc.aggregates[0].root.name, "CUST#1");
    let t = fmt::format(&sc);
    assert!(t.contains("aggregate `my db` root CUST#1 {") && t.contains("key `ims`: bytes(2) format 1") && t.contains("1 `a b`: string(1)"), "{t}");
    assert_eq!(parse::parse(&t).unwrap(), sc);
}

#[test]
fn ims_extensions_are_kept_verbatim() {
    let src = "schema s version 1
aggregate DB1 root SEG1 {
  ims aggregate {\"access\":\"HIDAM\",\"rmname\":null}
  key K1: bytes(8) format 1
  ims {\"bytes\":40,\"rules\":\"LLL\"}
  1 K1: string(8) ims {\"start\":1,\"seq\":\"U\"}
}
";
    let sc = load(src).unwrap();
    let a = &sc.aggregates[0];
    assert_eq!(a.ims, Some(Json::parse("{\"access\":\"HIDAM\",\"rmname\":null}").unwrap()));
    assert_eq!(a.root.ims.as_ref().and_then(|j| j.get("bytes")).and_then(|b| b.as_int()), Some(40));
    assert_eq!(a.root.fields[0].ims.as_ref().and_then(|j| j.get("seq")).and_then(|b| b.as_str()), Some("U"));
    assert_eq!(parse::parse(&fmt::format(&sc)).unwrap(), sc);
}

#[test]
fn database_and_psb_are_synonyms() {
    let a = load("schema s version 1\ndatabase A { key k: string(1) }\npsb p for program \"P\" { get A/{k} }\n").unwrap();
    let b = load("schema s version 1\naggregate A { key k: string(1) }\nprofile p for program \"P\" { get A/{k} }\n").unwrap();
    assert_eq!(a, b);
}

/// `listing index [include (fields)]` (spec/schema.md 4.8, IR `listing_index`): canonical
/// JSON written from the spec's rules, round trips through the formatter and the JSON, and a
/// field that is not the type's is refused.
#[test]
fn listing_indexes() {
    let src = "schema s version 1
aggregate A {
  key k: string(4)
  1 f: string(3)
  2 g: int16
  listing index include (f)
  child C [n: int16] unique {
    1 h: string(2)
    listing index
  }
}
";
    let s = load(src).unwrap();
    let j = canon::to_json(&s).canonical();
    assert!(j.contains(r#""listing_index":{"include":["f"]}"#), "{j}");
    assert!(j.contains(r#""listing_index":{}"#), "{j}");
    let again = parse::parse(&fmt::format(&s)).unwrap();
    assert_eq!(again, s);
    assert_eq!(canon::from_json(&Json::parse(&j).unwrap()).unwrap(), s);
    let e = errs(&src.replace("include (f)", "include (f, x)"));
    assert!(e.iter().any(|m| m.contains("listing index include (x): no such field")), "{e:?}");
    let e = errs(&src.replace("include (f)", "include (f, f)"));
    assert!(e.iter().any(|m| m.contains("include (f) twice")), "{e:?}");
}

/// `mask T.f partial(N, fixed)` (issue 24): a mask that shows the last N characters after a
/// fixed `***`. It reads, formats and round-trips through the canonical JSON as a mask of its
/// own, distinct from `partial(N)`; a missing or other word after the comma is an error.
#[test]
fn a_fixed_length_partial_mask_round_trips() {
    let src = "schema s version 1\naggregate Customer {\n  key id: string(4)\n  1 name: string(20)\n  2 tax: string(12)\n}\nprofile p for service \"svc\" {\n  get Customer/{id}\n  mask Customer.name partial(4, fixed)\n  mask Customer.tax partial(4)\n}\n";
    let sc = load(src).unwrap_or_else(|e| panic!("{}", oliviadb_schema::report("m.olv", &e)));
    let how: Vec<_> = sc.profile("p").unwrap().masks.iter().map(|m| m.how.clone()).collect();
    assert_eq!(how, [oliviadb_schema::ir::MaskHow::PartialFixed(4), oliviadb_schema::ir::MaskHow::Partial(4)]);
    let text = fmt::format(&sc);
    assert!(text.contains("mask Customer.name partial(4, fixed)") && text.contains("mask Customer.tax partial(4)\n"), "{text}");
    assert_eq!(parse::parse(&text).unwrap(), sc);
    let j = canon::canonical(&sc);
    assert!(j.contains("\"fixed\":true"), "{j}");
    assert_eq!(canon::parse_json(&j).unwrap(), sc);
    for bad in ["partial(4, fix)", "partial(4,)", "partial(4, fixed, fixed)"] {
        assert!(!errs(&src.replace("partial(4, fixed)", bad)).is_empty(), "{bad}");
    }
}

/// Two enum members with one stored value are refused (issue 124): the second would read back
/// as the first. Member names were already refused when repeated.
#[test]
fn an_enum_stored_value_used_by_two_members_is_refused() {
    let src = "schema s version 1
aggregate X {
  key id: string(4)
  1 e: enum { a = \"A\", b = \"A\" }
}
";
    let e = errs(src);
    assert_eq!(e, ["4:3: X.e: enum stored value \"A\" twice (a, b)"], "{e:#?}");
    let ok = "schema s version 1
aggregate X {
  key id: string(4)
  1 e: enum { a = \"A\", b = \"B\" }
}
";
    assert!(load(ok).is_ok());
}

/// Declarations that can never work are errors of `schema check` (issue 129): the server would
/// start and then refuse every request, or hold a proposal nobody can approve. Each message
/// follows from the rule it names: `propose` is the agent's way to write and `approve proposals
/// of` names agent profiles (spec/schema.md 6.3); a data subject is the root key
/// (spec/schema.md 3, `subject`); a width of 0 holds nothing.
#[test]
fn declarations_that_can_never_work_are_refused() {
    let e = errs(
        "schema s version 1
aggregate A {
  key a: string(2), b: string(2)
  subject a
  history 0d
  1 z: string(0)
  2 q: bytes(0)
}
profile svc for service \"svc\" {
  propose update A/{a}/{b}
  update A/{a}/{b} fields(z) except A.z
}
",
    );
    for want in [
        "A: subject needs a root key of one part, this one has 2",
        "A: history \"0d\" keeps nothing: use a duration above zero",
        "A.z: a fixed width of 0 holds nothing",
        "A.q: a fixed width of 0 holds nothing",
        "profile svc: `propose update A/{a}/{b}` is for agent profiles; a service writes with `update A/{a}/{b}`",
        "profile svc: update A/{a}/{b}: fields(z) and except name z, which contradict",
    ] {
        assert!(e.iter().any(|x| x.ends_with(want)), "missing {want:?} in {e:#?}");
    }
    // Two declarations of one thing are syntax errors at the second.
    let twice = load("schema s version 1\naggregate A {\n  key a: string(2)\n  history 1d\n  history 2d\n}\n").unwrap_err();
    assert!(twice[0].to_string().contains("history is declared twice"), "{twice:?}");
    let twice =
        load("schema s version 1\naggregate A { key a: string(2) }\nprofile p for service \"p\" {\n  txn scope aggregate\n  txn scope cross\n}\n").unwrap_err();
    assert!(twice[0].to_string().contains("txn scope is declared twice"), "{twice:?}");
}

/// A key part of width 0 holds nothing either, and a wide string or bytes field of a variant case
/// is as wide in every node as any other (issue 129).
#[test]
fn a_zero_width_key_part_is_refused_and_a_wide_variant_field_is_warned_of() {
    let e = errs("schema s version 1\naggregate A {\n  key k: string(0)\n  child B [n: bytes(0)] { 1 x: int32 }\n}\n");
    for want in ["A.k: a fixed width of 0 holds nothing", "B.n: a fixed width of 0 holds nothing"] {
        assert!(e.iter().any(|x| x.ends_with(want)), "missing {want:?} in {e:#?}");
    }
    let s =
        load("schema s version 1\naggregate A {\n  key k: string(3)\n  1 kind: string(1)\n  variant on kind {\n    \"A\" { 2 big: string(9000) }\n  }\n}\n")
            .unwrap();
    let w = oliviadb_schema::lint::warnings(&s);
    assert!(w.iter().any(|x| x.contains("A.big: a fixed width of 9000 bytes")), "{w:?}");
}

/// `consistency follower max_lag 0s` is a profile that nearly every follower refuses (issue 160).
#[test]
fn a_follower_lag_of_zero_is_warned_of() {
    let src = |lag: &str| {
        format!(
            "schema s version 1\naggregate A {{ key k: string(3) }}\nprofile r for service \"r\" {{\n  consistency follower max_lag {lag}\n  get A/{{k}}\n}}\n"
        )
    };
    let w = oliviadb_schema::lint::warnings(&load(&src("0s")).unwrap());
    assert!(w.iter().any(|x| x.starts_with("profile r: consistency follower max_lag 0s")), "{w:?}");
    let w = oliviadb_schema::lint::warnings(&load(&src("1s")).unwrap());
    assert!(w.iter().all(|x| !x.contains("max_lag")), "{w:?}");
}

/// `schema check` applies the limit the server applies when it opens an aggregate (254 node
/// types; issue 137), naming the aggregate, the count and the limit; and a schema nested far
/// beyond it is a syntax error, not a stack overflow (issue 136).
#[test]
fn the_node_type_limit_is_checked_and_deep_nesting_is_refused() {
    let mut src = String::from("schema s version 1\naggregate Big {\n  key id: string(4)\n");
    for i in 0..300 {
        src.push_str(&format!("  child C{i} ordered {{ 1 v: string(2) }}\n"));
    }
    src.push_str("}\n");
    let e = errs(&src);
    assert_eq!(e.len(), 1, "{e:#?}");
    assert!(e[0].contains("Big: 301 node types, at most 254 in one aggregate"), "{e:#?}");
    let mut deep = String::from("schema s version 1\naggregate D {\n  key id: string(4)\n");
    for i in 0..20_000 {
        deep.push_str(&format!("child N{i} ordered {{\n"));
    }
    let e = errs(&deep);
    assert!(e.iter().any(|m| m.contains("nested more than 254 deep")), "{e:#?}");
    let mut ok = String::from("schema s version 1\naggregate A {\n  key id: string(4)\n");
    for i in 0..253 {
        ok.push_str(&format!("child N{i} ordered {{\n"));
    }
    ok.push_str(&"}\n".repeat(254));
    assert!(load(&ok).is_ok(), "254 types, 253 deep");
}
