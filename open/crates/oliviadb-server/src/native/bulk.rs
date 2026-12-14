// SPDX-License-Identifier: Apache-2.0

use super::{
    Native,
    keys::{Ord, Src},
    rk,
    write::WriteOp,
};
use crate::{
    App, Problem,
    auth::Caller,
    bulk::{forbidden, invalid},
};
use oliviadb_schema::guard::Access;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

// The binary point key is disjoint from native nodes, secondary indexes and layouts.
fn job_key(caller: &Caller, job: &str) -> Vec<u8> {
    let identity = json!([caller.identity.tenant, caller.identity.principal, job]);
    rk(b"bulk-load/", &Sha256::digest(identity.to_string()))
}

const COMMITTED: &str = "bulk-batch-committed";

struct Checkpoint<'a> {
    source: &'a [u8],
    offset: u64,
    next: u64,
    digest: &'a [u8],
}

impl<'a> Checkpoint<'a> {
    fn decode(value: &'a [u8], source: &str) -> Result<Self, Problem> {
        let v: &[u8; 112] = value.try_into().map_err(|_| Problem::new(500, "internal", "invalid bulk checkpoint"))?;
        let c = Self {
            source: &v[..64],
            offset: u64::from_be_bytes(v[64..72].try_into().unwrap()),
            next: u64::from_be_bytes(v[72..80].try_into().unwrap()),
            digest: &v[80..],
        };
        if c.source != source.as_bytes() {
            return Err(Problem::new(409, "bulk-source-mismatch", "that bulk load job belongs to another input"));
        }
        Ok(c)
    }

    fn encode(&self) -> Vec<u8> {
        [self.source, &self.offset.to_be_bytes(), &self.next.to_be_bytes(), self.digest].concat()
    }
}

impl Native {
    pub(crate) fn bulk_read(&self, app: &App, caller: &Caller, path: &str, q: &BTreeMap<String, String>) -> Result<Value, Problem> {
        self.local_only("bulk export")?;
        let v = self.view(app, caller)?;
        if v.guard.profile.observe {
            return Err(forbidden("bulk export needs an enforcing access profile"));
        }
        let at = v.guard.consistency(app.provider.freshness(), true);
        if !at.allowed {
            return Err(super::problem_of(&at));
        }
        let (agg, steps, listing) = self.parse(path, false)?;
        let ty = listing.ok_or_else(|| invalid("bulk export path must name a type listing"))?;
        let limit: u64 = q["limit"].parse().map_err(|_| invalid("invalid bulk limit"))?;
        let check = |ty: usize, decision: oliviadb_schema::guard::Decision| -> Result<(), Problem> {
            if !decision.allowed {
                return Err(super::problem_of(&decision));
            }
            let t = &agg.types[ty];
            // Raw key parts appear in paths and in the page cursor. Refuse rather than
            // produce either an unusable masked path or a side channel via `next`.
            if t.key.iter().any(|k| {
                Self::mask_of(&v, agg, t, &k.name).is_some()
                    || decision.fields.as_ref().is_some_and(|f| !f.contains(&k.name))
                    || decision.except.contains(&k.name)
            }) {
                return Err(forbidden("bulk export needs unmasked path keys"));
            }
            Ok(())
        };
        for (i, step) in steps.iter().enumerate() {
            check(step.ty, v.guard.check(&agg.guard_path(&steps[..=i], None), &Access::Get))?;
        }
        check(ty, v.guard.check(&agg.guard_path(&steps, listing), &Access::List { limit: Some(limit) }))?;
        self.get_as(app, caller, path, q, None).map(super::Reply::into_value)
    }

    pub(crate) fn bulk_status(&self, app: &App, caller: &Caller, job: &str, source: &str) -> Result<Value, Problem> {
        let v = self.view(app, caller)?;
        if v.guard.profile.observe {
            return Err(forbidden("bulk load needs an enforcing access profile"));
        }
        let key = job_key(caller, job);
        let next = self.read_at(None, |mut s, _| {
            let value = s.get(&key)?;
            value.as_deref().map(|b| Checkpoint::decode(b, source).map(|p| p.next)).transpose().map(|p| p.unwrap_or(0))
        })?;
        Ok(json!({"next": next.to_string()}))
    }

    pub(crate) fn bulk_load(&self, app: &App, caller: &Caller, job: &str, source: &str, offset: u64, records: &[Value]) -> Result<Value, Problem> {
        let v = self.view(app, caller)?;
        if v.guard.profile.observe {
            return Err(forbidden("bulk load needs an enforcing access profile"));
        }
        let next = offset.checked_add(records.len() as u64).ok_or_else(|| invalid("offset overflow"))?;
        let key = job_key(caller, job);
        let digest = Sha256::digest(serde_json::to_vec(records).map_err(|e| invalid(e.to_string()))?);
        let checkpoint = Checkpoint { source: source.as_bytes(), offset, next, digest: &digest };
        let gate = |tx: &mut dyn super::Transaction| -> Result<(), Problem> {
            let expected = match tx.get(&key)? {
                Some(value) => {
                    let prev = Checkpoint::decode(&value, source)?;
                    if prev.offset == offset && prev.next == next && prev.digest == digest.as_slice() {
                        return Err(Problem::new(409, COMMITTED, "this batch already committed"));
                    }
                    prev.next
                }
                None => 0,
            };
            if offset != expected {
                return Err(Problem::new(409, "bulk-offset-mismatch", format!("expected bulk offset {expected}")));
            }
            tx.put(&key, &checkpoint.encode())
        };
        let ops = records
            .iter()
            .map(|r| {
                let obj = r.as_object().filter(|o| o.len() == 2).ok_or_else(|| invalid("record: expected path and fields"))?;
                let path = obj.get("path").and_then(Value::as_str).ok_or_else(|| invalid("record.path: a path"))?;
                let fields = obj.get("fields").and_then(Value::as_object).ok_or_else(|| invalid("record.fields: an object"))?;
                let (_, steps, listing) = self.parse(path, false)?;
                if listing.is_some() || steps.iter().any(|s| matches!(s.ord, Some(Ord::Pos(_) | Ord::Unnamed))) {
                    return Err(invalid("bulk load records must name exact paths, including any twin ordinal"));
                }
                let raw = serde_json::to_vec(&json!({"fields": fields})).map_err(|e| invalid(e.to_string()))?;
                WriteOp::from_body("insert", path, &super::body_obj(&raw)?)
            })
            .collect::<Result<Vec<_>, _>>()?;
        match self.write_gated(app, &v, &ops, None, None, Some(&gate)) {
            Ok(_) => Ok(json!({"next": next.to_string(), "replayed": false})),
            Err(p) if p.kind == COMMITTED => Ok(json!({"next": next.to_string(), "replayed": true})),
            Err(p) => Err(p),
        }
    }
}
