// SPDX-License-Identifier: Apache-2.0
//! Small native JSON client for local operator commands. The Unix socket keeps
//! cleartext native authentication off the network; credentials never go in arguments.

use serde_json::Value;
use std::io::{BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

pub(crate) const REORG: u8 = 0x13;
pub(crate) const BULK: u8 = 0x14;
const MAX_FRAME: usize = 1 << 20;

pub(crate) struct Client(UnixStream);

// Native fields use unsigned LEB128 lengths; only the frame header is fixed width.
fn varint(out: &mut Vec<u8>, mut n: usize) {
    while n >= 128 {
        out.push((n as u8) | 128);
        n >>= 7;
    }
    out.push(n as u8);
}

fn lp(out: &mut Vec<u8>, bytes: &[u8]) {
    varint(out, bytes.len());
    out.extend_from_slice(bytes);
}

fn json_bytes(reply: &[u8]) -> Result<&[u8], String> {
    let bad = || "invalid native JSON result length".to_string();
    let mut len = 0;
    for (i, &byte) in reply.iter().take(3).enumerate() {
        len |= usize::from(byte & 127) << (7 * i);
        if byte & 128 == 0 {
            return (reply.len() == i + 1 + len).then(|| &reply[i + 1..]).ok_or_else(bad);
        }
    }
    Err(bad())
}

impl Client {
    pub(crate) fn connect(path: &Path) -> Result<Self, String> {
        let socket = UnixStream::connect(path).map_err(|e| format!("native socket: {e}"))?;
        socket.set_read_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
        socket.set_write_timeout(Some(Duration::from_secs(30))).map_err(|e| e.to_string())?;
        let mut client = Client(socket);
        let (op, ready) = client.exchange(0x01, &[0, 1, 0, 1, 0])?;
        if op != 0x02 || ready.get(..2) != Some(&[0, 1]) {
            return Err("native listener did not negotiate version 1".into());
        }
        let mut line = String::new();
        std::io::stdin().lock().take(16385).read_line(&mut line).map_err(|_| "could not read the API key from standard input")?;
        let key = line.trim_end_matches(['\r', '\n']);
        if key.is_empty() || line.len() > 16384 {
            return Err("supply one API key on standard input (maximum 16384 bytes)".into());
        }
        let mut auth = vec![];
        lp(&mut auth, b"token");
        lp(&mut auth, key.as_bytes());
        if client.exchange(0x03, &auth)?.0 != 0x04 {
            return Err("native authentication failed".into());
        }
        Ok(client)
    }

    fn exchange(&mut self, op: u8, body: &[u8]) -> Result<(u8, Vec<u8>), String> {
        if body.len() + 10 > MAX_FRAME {
            return Err("native request exceeds the frame limit".into());
        }
        self.0.write_all(&((body.len() + 6) as u32).to_be_bytes()).map_err(|e| e.to_string())?;
        self.0.write_all(&[op, 0, 0, 0, 0, 1]).map_err(|e| e.to_string())?;
        self.0.write_all(body).map_err(|e| e.to_string())?;
        let mut header = [0; 10];
        self.0.read_exact(&mut header).map_err(|e| format!("native reply: {e}"))?;
        let len = u32::from_be_bytes(header[..4].try_into().unwrap()) as usize;
        if !(6..=MAX_FRAME - 4).contains(&len) || header[5..] != [0, 0, 0, 0, 1] {
            return Err("invalid native reply header".into());
        }
        let mut response = vec![0; len - 6];
        self.0.read_exact(&mut response).map_err(|e| format!("native reply: {e}"))?;
        Ok((header[4], response))
    }

    pub(crate) fn call(&mut self, route: u8, path: &str, query: &[(&str, &str)], body: &[u8]) -> Result<Value, String> {
        let mut req = vec![route];
        lp(&mut req, path.as_bytes());
        varint(&mut req, query.len());
        for (k, v) in query {
            lp(&mut req, k.as_bytes());
            lp(&mut req, v.as_bytes());
        }
        lp(&mut req, body);
        let (op, reply) = self.exchange(0x10, &req)?;
        if !matches!(op, 0x13 | 0x14) || reply.len() < 3 {
            return Err("expected a native JSON result".into());
        }
        let v: Value = serde_json::from_slice(json_bytes(&reply[2..])?).map_err(|e| format!("native JSON: {e}"))?;
        if op == 0x14 {
            return Err(format!("native request failed ({}): {}", u16::from_be_bytes(reply[..2].try_into().unwrap()), v["detail"]));
        }
        Ok(v)
    }
}
