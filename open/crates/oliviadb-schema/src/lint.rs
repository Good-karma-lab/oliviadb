// SPDX-License-Identifier: Apache-2.0
//! Warnings of `oliviadb schema check`: declarations that pass the check and work, but have no
//! effect or cost more than the author may expect (issue 129). They never fail a check; what
//! cannot work at all is an error (`validate.rs`).

use crate::ir::*;

/// A fixed width above this many bytes is worth a warning: every node of the type stores it
/// in full, whatever the value holds.
pub const WIDE_FIELD: u32 = 4096;

fn types<'a>(n: &'a NodeType, at: String, out: &mut Vec<(String, &'a NodeType)>) {
    out.push((at.clone(), n));
    for c in &n.children {
        types(c, format!("{at}/{}", c.name), out);
    }
}

/// The warnings of a checked schema, one line each (`Where: what`).
pub fn warnings(sc: &Schema) -> Vec<String> {
    let mut out = vec![];
    let mut all = vec![];
    for a in &sc.aggregates {
        types(&a.root, a.name.clone(), &mut all);
    }
    for (tp, n) in &all {
        for f in n.all_fields() {
            let width = match f.ty {
                Type::String { len, .. } => Some(len),
                Type::Bytes(len) => Some(len),
                _ => None,
            };
            if let Some(w) = width.filter(|w| *w > WIDE_FIELD) {
                out.push(format!(
                    "{tp}.{}: a fixed width of {w} bytes is stored in full in every node of the type, whatever the value holds (about {} KiB per node); use `text` for long values",
                    f.name,
                    w.div_ceil(1024)
                ));
            }
        }
    }
    for i in &sc.indexes {
        if i.unique && i.asynchronous {
            out.push(format!(
                "index {}: unique async does not check uniqueness when the write commits (the entry is built afterwards); use a sync index where a duplicate must be refused",
                i.name
            ));
        }
    }
    for p in &sc.profiles {
        if let Level::Follower { max_lag_ms: Some(0) } = p.consistency.level {
            out.push(format!(
                "profile {}: consistency follower max_lag 0s accepts a follower only when it is exactly at the leader's version, so reads are refused (503) on nearly every follower while the leader writes; use a lag the application can live with (`max_lag 1s`), or `consistency strong` to read at the leader only",
                p.name
            ));
        }
        for g in &p.grants {
            if g.verb == Verb::Insert && g.fields.is_some() {
                out.push(format!(
                    "profile {}: insert {} fields(...) has no effect: an insert gives every field of the type (`fields` limits what update, get and the others show or change)",
                    p.name, g.path
                ));
            }
            for e in &g.except {
                let Some((tp, field)) = e.rsplit_once('.') else { continue };
                if let Some((_, n)) = all.iter().find(|(t, _)| t == tp)
                    && n.key.iter().any(|k| k.name == field)
                {
                    out.push(format!("profile {}: except {e} has no effect: {field} is part of the key of {tp}, which every grant on the node shows", p.name));
                }
            }
        }
    }
    out
}

/// The warnings that need the source text (`schema check`, `profile check`): a keyed child type that
/// says neither `unique` nor `duplicate`. Its key is not unique by default (the root's is): a repeated
/// key makes a twin with an ordinal in its path (`Entry/R1~02`) instead of a 409 conflict, so a retried
/// insert is written twice and the key alone cannot be read back (issue 247). Empty for JSON input.
pub fn source_warnings(text: &str) -> Vec<String> {
    if text.trim_start().starts_with('{') {
        return vec![];
    }
    let Ok((_, spans)) = crate::parse::parse_spans(text) else { return vec![] };
    let mut v: Vec<(&(usize, usize), &String)> = spans.iter().filter(|(k, _)| k.starts_with("twins-default/")).map(|(k, at)| (at, k)).collect();
    v.sort();
    v.into_iter()
        .map(|((line, col), k)| {
            let tp = &k["twins-default/".len()..];
            format!(
                "{line}:{col}: {tp}: a keyed child type with neither `unique` nor `duplicate` allows duplicate keys: a repeated key makes a twin (an ordinal such as ~02 in its path) instead of a 409, so a retried insert is written twice and the key alone does not name one node; write `unique` where the key names one node, `duplicate` where twins are meant"
            )
        })
        .collect()
}
