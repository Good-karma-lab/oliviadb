// SPDX-License-Identifier: Apache-2.0
//! Filters over a bounded listing (`where`, spec/native-protocol.md 4.5): the same
//! conditions as the `check` of a transaction, evaluated on the nodes a listing reads.
//!
//! A condition may name only a field the caller's profile shows as it is stored: a
//! masked field or one the grant leaves out is 403, as it is for `check`, because the
//! matches (or their number) would tell the value. Rows rules apply before a filter: a node
//! the profile hides is neither a match nor counted.

use super::keys::inv;
use super::{Agg, Native, TypeInfo, View};
use crate::Problem;
use oliviadb_core::json::Json;
use oliviadb_schema::guard::Decision;
use oliviadb_schema::ir::Type;
use std::collections::BTreeMap;

pub(crate) const COMPARISONS: [&str; 6] = ["eq", "ne", "gt", "ge", "lt", "le"];

/// Whether `have` stands in the relation `cmp` to `want` for a field of type `ty`. The order
/// comparisons exist for numbers, strings, dates and timestamps; the rest compares only for
/// equality. An `Err` is the reason the values cannot be compared.
pub(crate) fn cmp_holds(ty: &Type, have: &Json, cmp: &str, want: &Json) -> Result<bool, String> {
    // An absent value (`null`, spec/schema.md 3): `eq null` and `ne null` tell absent from present;
    // an absent field fails every comparison with a value, `ne` included, as SQL's NULL does
    // (PostgreSQL, "Comparison Functions and Operators").
    match (have, want) {
        (_, Json::Null) => {
            return match cmp {
                "eq" => Ok(matches!(have, Json::Null)),
                "ne" => Ok(!matches!(have, Json::Null)),
                _ => Err(format!("{cmp} does not compare with null; use eq or ne")),
            };
        }
        (Json::Null, _) => return Ok(false),
        _ => {}
    }
    let (equal, order) = oliviadb_schema::codec::compare_value(ty, have, want)?;
    use std::cmp::Ordering::{Greater, Less};
    Ok(match cmp {
        "eq" => equal,
        "ne" => !equal,
        _ => {
            let o = order.ok_or_else(|| format!("{cmp} compares numbers, strings, dates and timestamps; this field is only compared with eq or ne"))?;
            match cmp {
                "gt" => o == Greater,
                "ge" => o != Less,
                "lt" => o == Less,
                _ => o != Greater,
            }
        }
    })
}

struct Cond {
    field: String,
    cmp: &'static str,
    want: Json,
    ty: Type,
}

/// A parsed `where`: every condition must hold.
pub(crate) struct Filter(Vec<Cond>);

impl Filter {
    /// Whether a node's fields satisfy every condition. A node without a value of a field
    /// does not match.
    pub(crate) fn matches(&self, fields: &[(String, Json)]) -> Result<bool, Problem> {
        for c in &self.0 {
            let Some((_, have)) = fields.iter().find(|(n, _)| *n == c.field) else { return Ok(false) };
            if !cmp_holds(&c.ty, have, c.cmp, &c.want).map_err(|e| inv(format!("where {}: {e}", c.field)).with("field", c.field.clone()))? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

impl Native {
    /// The `where` of a listing request: a JSON object of field to value (equality) or to an
    /// object of `eq`, `ne`, `gt`, `ge`, `lt`, `le` with values (all must hold). `None` when
    /// the request has none.
    pub(crate) fn parse_filter(&self, v: &View, agg: &Agg, ty: &TypeInfo, d: &Decision, q: &BTreeMap<String, String>) -> Result<Option<Filter>, Problem> {
        let Some(text) = q.get("where") else { return Ok(None) };
        let obj = match Json::parse_decimals(text) {
            Ok(Json::Obj(o)) if !o.is_empty() => o,
            Ok(_) => return Err(inv("where: a JSON object of field values, not empty")),
            Err(e) => return Err(inv(format!("where: not JSON: {e}"))),
        };
        let mut conds = vec![];
        for (f, want) in obj {
            let info = ty
                .codec
                .fields()
                .into_iter()
                .find(|x| x.name == f)
                .ok_or_else(|| inv(format!("where {f}: no such field of {}", ty.tpath)).with("field", f.clone()))?;
            // A condition on a value the caller cannot read would tell it the value.
            if !Self::field_shown(v, agg, ty, d, &f) {
                return Err(Problem::new(
                    403,
                    "forbidden",
                    format!("{}: where {f}: the profile does not show this field of {}", oliviadb_mcp::REFUSED_BY_PROFILE, ty.tpath),
                ));
            }
            let mut add = |cmp: &str, val: &Json| -> Result<(), Problem> {
                let cmp = COMPARISONS
                    .iter()
                    .find(|c| **c == cmp)
                    .ok_or_else(|| inv(format!("where {f}: {cmp:?}: eq, ne, gt, ge, lt or le")).with("field", f.clone()))?;
                if matches!(val, Json::Obj(_) | Json::Arr(_)) || (matches!(val, Json::Null) && !matches!(*cmp, "eq" | "ne")) {
                    return Err(inv(format!("where {f}: a value, or an object of eq, ne, gt, ge, lt, le with values")).with("field", f.clone()));
                }
                // A value that is not valid for the field (`"banana"` for a date) is refused
                // here, whether or not a node is examined.
                if !matches!(val, Json::Null) {
                    cmp_holds(&info.ty, val, "eq", val).map_err(|e| inv(format!("where {f}: {e}")).with("field", f.clone()))?;
                }
                conds.push(Cond { field: f.clone(), cmp, want: val.clone(), ty: info.ty.clone() });
                Ok(())
            };
            match &want {
                Json::Obj(m) if !m.is_empty() => {
                    for (c, x) in m {
                        add(c, x)?;
                    }
                }
                x => add("eq", x)?,
            }
        }
        Ok(Some(Filter(conds)))
    }
}

/// `aggregate=sum:FIELD`, `min:FIELD` or `max:FIELD` on a listing (spec/native-protocol.md 4.7): an
/// aggregate of a field over the nodes a bounded listing page examined and matched. Exactness
/// follows PostgreSQL's aggregate functions (docs, "Aggregate Functions", `sum`, `min`, `max`):
/// a null input (a node without a value of the field) is ignored, and the aggregate of no input is
/// null. A sum is exact: integers and decimals are added as integers (a decimal at its own scale), a
/// float is refused because its sum depends on the order of the additions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AggOp {
    Sum,
    Min,
    Max,
}

pub(crate) struct Aggregate {
    op: AggOp,
    field: String,
    ty: Type,
    /// Nodes matched that had a value of the field.
    values: u64,
    sum: i128,
    best: Option<Json>,
}

impl Aggregate {
    /// Adds a node's fields. A node without a value (absent or null) is ignored.
    pub(crate) fn add(&mut self, fields: &[(String, Json)]) -> Result<(), Problem> {
        let Some((_, have)) = fields.iter().find(|(n, _)| *n == self.field) else { return Ok(()) };
        if matches!(have, Json::Null) {
            return Ok(());
        }
        let bad = |e: String| inv(format!("aggregate {}: {e}", self.field)).with("field", self.field.clone());
        self.values += 1;
        match self.op {
            AggOp::Sum => {
                let x = match &self.ty {
                    Type::Int { .. } => oliviadb_schema::codec::json_int(have).map_err(bad)?,
                    Type::Decimal { scale, .. } => {
                        let t = match have {
                            Json::Int(i) => i.to_string(),
                            Json::Str(s) | Json::Num(s) => s.clone(),
                            _ => return Err(bad("a number expected".into())),
                        };
                        oliviadb_schema::codec::parse_decimal(&t, 38, u32::from(*scale)).map_err(bad)?
                    }
                    _ => unreachable!("checked when the aggregate was parsed"),
                };
                // 38 digits (docs/queries.md): the i128 range is wider (39 digits), so a sum of
                // 10^38 or more is refused too (#277).
                const LIMIT: i128 = 10i128.pow(38);
                self.sum = self.sum.checked_add(x).filter(|s| s.unsigned_abs() < LIMIT as u128).ok_or_else(|| {
                    inv(format!("aggregate overflow: the sum of {} does not fit 38 digits; ask for a smaller range (limit, after, to)", self.field))
                        .with("field", self.field.clone())
                })?;
            }
            AggOp::Min | AggOp::Max => {
                let better = match &self.best {
                    None => true,
                    Some(b) => {
                        let (_, ord) = oliviadb_schema::codec::compare_value(&self.ty, have, b).map_err(bad)?;
                        let ord = ord.ok_or_else(|| bad("this type has no order".into()))?;
                        if self.op == AggOp::Min { ord.is_lt() } else { ord.is_gt() }
                    }
                };
                if better {
                    self.best = Some(have.clone());
                }
            }
        }
        Ok(())
    }

    /// `{"op", "field", "value", "values"}`: `value` is null when no node had a value; a sum is text
    /// (an integer's, or a decimal with the field's scale), a minimum or maximum is the field's own value.
    pub(crate) fn answer(&self) -> serde_json::Value {
        let op = match self.op {
            AggOp::Sum => "sum",
            AggOp::Min => "min",
            AggOp::Max => "max",
        };
        let value = match self.op {
            _ if self.values == 0 => serde_json::Value::Null,
            AggOp::Sum => {
                let scale = if let Type::Decimal { scale, .. } = &self.ty { u32::from(*scale) } else { 0 };
                serde_json::Value::String(oliviadb_schema::codec::decimal_text(self.sum, scale))
            }
            _ => match self.best.as_ref().expect("a value was seen") {
                Json::Int(i) => serde_json::json!(i),
                Json::Bool(b) => serde_json::json!(b),
                Json::Num(s) => serde_json::from_str(s).unwrap_or_else(|_| serde_json::Value::String(s.clone())),
                Json::Str(s) => serde_json::Value::String(s.clone()),
                other => serde_json::Value::String(other.canonical()),
            },
        };
        serde_json::json!({"op": op, "field": self.field, "value": value, "values": self.values})
    }
}

impl Native {
    /// The `aggregate` of a listing request. `None` when the request has none.
    pub(crate) fn parse_aggregate(&self, v: &View, agg: &Agg, ty: &TypeInfo, d: &Decision, q: &BTreeMap<String, String>) -> Result<Option<Aggregate>, Problem> {
        let Some(text) = q.get("aggregate") else { return Ok(None) };
        let (op, field) = text.split_once(':').ok_or_else(|| inv("aggregate: sum:FIELD, min:FIELD or max:FIELD"))?;
        let op = match op {
            "sum" => AggOp::Sum,
            "min" => AggOp::Min,
            "max" => AggOp::Max,
            _ => return Err(inv(format!("aggregate: {op:?}: sum, min or max"))),
        };
        let info = ty
            .codec
            .fields()
            .into_iter()
            .find(|x| x.name == field)
            .ok_or_else(|| inv(format!("aggregate {field}: no such field of {}", ty.tpath)).with("field", field.to_string()))?;
        // An aggregate of a value the caller cannot read would tell it the value (a sum of one node is the
        // value, and a minimum is a value): the field must be shown as it is stored, as for `where`.
        if !Self::field_shown(v, agg, ty, d, field) {
            return Err(Problem::new(
                403,
                "forbidden",
                format!("{}: aggregate {field}: the profile does not show this field of {}", oliviadb_mcp::REFUSED_BY_PROFILE, ty.tpath),
            ));
        }
        let ok = matches!(
            (&info.ty, op),
            (Type::Int { .. } | Type::Decimal { .. }, _)
                | (Type::Float64 | Type::String { .. } | Type::Text | Type::Date | Type::Timestamp, AggOp::Min | AggOp::Max)
        );
        if !ok {
            let why = match (&info.ty, op) {
                (Type::Float64, AggOp::Sum) => {
                    "the sum of a float depends on the order of the additions, so it is not offered; use a decimal field".to_string()
                }
                (_, AggOp::Sum) => "sum is for integer and decimal fields".to_string(),
                _ => "min and max are for numbers, strings, dates and timestamps".to_string(),
            };
            return Err(inv(format!("aggregate {field}: {why}")).with("field", field.to_string()));
        }
        Ok(Some(Aggregate { op, field: field.to_string(), ty: info.ty.clone(), values: 0, sum: 0, best: None }))
    }
}
