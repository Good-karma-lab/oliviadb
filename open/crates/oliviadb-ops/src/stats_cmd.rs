// SPDX-License-Identifier: Apache-2.0
//! `oliviadb stats --native-socket FILE [--refresh] [--json]`: per-type records, bytes, index
//! sizes and growth of an `oliviadb-server`, from its latest sample (`ADMIN_STATS`, path `types`).

use crate::admin::Client;
use serde_json::Value;
use std::io::Write;
use std::path::Path;

const ADMIN_STATS: u8 = 0x0D;

fn n(v: &Value, k: &str) -> String {
    v[k].as_i64().map_or_else(|| "-".into(), |x| x.to_string())
}

fn rows(out: &mut String, title: &str, items: &Value, cols: [&str; 3]) {
    out.push_str(&format!("{title}\n{:<12} {:<28} {:<24} {:>10} {:>14} {:>14}\n", cols[0], cols[1], cols[2], "records", "bytes", "bytes/hour"));
    for r in items.as_array().into_iter().flatten() {
        let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
        out.push_str(&format!(
            "{:<12} {:<28} {:<24} {:>10} {:>14} {:>14}\n",
            s(cols[0]),
            s(cols[1]),
            s(cols[2]),
            n(r, "records"),
            n(r, "bytes"),
            n(r, "growth_bytes_per_hour")
        ));
    }
}

pub fn run(args: &[String], out: &mut dyn Write) -> Result<i32, String> {
    let (mut socket, mut refresh, mut json) = (None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--native-socket" if socket.is_none() => socket = Some(it.next().ok_or("--native-socket needs a path")?),
            "--refresh" => refresh = true,
            "--json" => json = true,
            _ => return Err(format!("unexpected argument {a}")),
        }
    }
    let mut client = Client::connect(Path::new(socket.ok_or("--native-socket is required")?))?;
    let q = if refresh { vec![("refresh", "1")] } else { vec![] };
    let v = client.call(ADMIN_STATS, "types", &q, &[])?;
    if json {
        writeln!(out, "{v}").map_err(|e| e.to_string())?;
        return Ok(0);
    }
    let mut t = format!(
        "sampled at {} ms, version {}, scan {} ms, {} sample(s) over {:.2} h\n\n",
        n(&v, "sampled_at_ms"),
        v["version"].as_str().unwrap_or(""),
        n(&v, "scan_ms"),
        n(&v, "samples"),
        v["window_hours"].as_f64().unwrap_or(0.0)
    );
    rows(&mut t, "Node types", &v["types"], ["tenant", "aggregate", "type"]);
    t.push('\n');
    rows(&mut t, "Indexes", &v["indexes"], ["tenant", "kind", "name"]);
    t.push_str("\nSystem and agent state\n");
    for r in v["system"].as_array().into_iter().flatten() {
        t.push_str(&format!("{:<14} {:>10} records {:>14} bytes\n", r["class"].as_str().unwrap_or(""), n(r, "records"), n(r, "bytes")));
    }
    write!(out, "{t}").map_err(|e| e.to_string())?;
    Ok(0)
}
