// SPDX-License-Identifier: Apache-2.0
//! `ORDER BY` the key with a `LIMIT`, and bounds on the key, over a DL/I replica read in
//! key order: the statement reads about what it returns instead of the whole table (a page of
//! 50 customers read all 10,000 first). The expected rows follow from SQL's own rules
//! (PostgreSQL 16 documentation, 7.5 "Sorting Rows", 7.6 "LIMIT and OFFSET", 9.2 "Comparison
//! Functions and Operators") applied to the keys the test writes; the entries examined are the
//! statement's own count of entries read (`Session::last_read`).

use oliviadb_dli::{PcbRef, Runtime, Status, System};
use oliviadb_dli_view::agentpsb::AgentPsb;
use oliviadb_sql::exec::{Limits, Session};
use std::sync::{Arc, Mutex};

const DBD: &str = "         DBD   NAME=PARTDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=PART,PARENT=0,BYTES=20
         FIELD NAME=(PARTNO,SEQ,U),BYTES=6,START=1
         FIELD NAME=DESC,BYTES=14,START=7
         DBDGEN
         FINISH
         END
";
const LOADER: &str = "         PCB   TYPE=DB,DBDNAME=PARTDB,PROCOPT=A,KEYLEN=6
         SENSEG NAME=PART,PARENT=0
         PSBGEN LANG=COBOL,PSBNAME=PARTLOAD
         END
";
const REPORTS: &str = "         PCB   TYPE=DB,DBDNAME=PARTDB,PROCOPT=G,KEYLEN=6
         SENSEG NAME=PART,PARENT=0
         ROWS  DBDNAME=PARTDB,ALL=YES
         PSBGEN LANG=COBOL,PSBNAME=REPORTS
         END
";
const PARTS: u32 = 1000;

fn session(tag: &str, rt: Runtime) -> Session {
    let d = std::env::temp_dir().join(format!("oliviadb-sql-keyorder-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut sys = System::open(oliviadb_core::vfs::OsVfs::arc(), d.to_str().unwrap(), oliviadb_core::Options::default()).unwrap();
    sys.define_dbd(DBD).unwrap();
    sys.define_psb(LOADER).unwrap();
    let mut prog = sys.schedule("PARTLOAD", rt).unwrap();
    let mut mask = vec![0u8; prog.mask_len(PcbRef::Db(0))];
    prog.init_mask(PcbRef::Db(0), &mut mask);
    // Written from the highest key down: the order the rows come back in is the key's.
    for n in (1..=PARTS).rev() {
        let seg = format!("P{n:05}{:<14}", "X");
        let mut io = rt.charset.encode(seg.as_bytes());
        let (func, ssa) = (rt.charset.encode(b"ISRT"), rt.charset.encode(b"PART     "));
        let st = prog.call(&mut sys, &func, PcbRef::Db(0), &mut mask, &mut io, &[ssa.as_slice()]);
        assert_eq!(st, Status::OK, "{seg}: {:?}", prog.last_error());
    }
    prog.sync_point(&mut sys).unwrap();
    drop(prog);
    let src = Arc::new(oliviadb_dli_view::replica::ReplicaSource::new(Arc::new(Mutex::new(sys)), &["PARTDB"], rt).unwrap());
    let psb = AgentPsb::parse(REPORTS).unwrap();
    let (tables, data) = oliviadb_sql::data::dli_session(src, &psb, Default::default(), [7; 32], None).unwrap();
    Session::with_data(tables, data, Limits::default())
}

fn keys(s: &mut Session, q: &str) -> Vec<String> {
    let rs = s.query(q).unwrap_or_else(|e| panic!("{q}: {e}"));
    oliviadb_sql::server::text_rows(&rs).into_iter().map(|r| r[0].clone().unwrap()).collect()
}

fn examined(s: &mut Session, q: &str) -> u64 {
    s.query(q).unwrap_or_else(|e| panic!("{q}: {e}"));
    s.last_read.get()
}

fn want(from: u32, n: u32) -> Vec<String> {
    (from..from + n).map(|i| format!("P{i:05}")).collect()
}

#[test]
fn a_page_reads_about_its_rows_and_returns_the_keys_in_order() {
    let mut s = session("page", Runtime::ASCII_LE);
    let page = "SELECT partno FROM partdb.part WHERE partno > 'P00100' ORDER BY partno LIMIT 50";
    assert_eq!(keys(&mut s, page), want(101, 50));
    let n = examined(&mut s, page);
    assert!(n < 200, "{n} entries: a page of 50 of {PARTS} parts reads about 50 entries");
    let page = "SELECT partno FROM partdb.part WHERE partno >= 'P00100' ORDER BY partno LIMIT 3";
    assert_eq!(keys(&mut s, page), want(100, 3));
    // A bound that is no key: the next key above it.
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno >= 'P00100x' ORDER BY partno LIMIT 2"), want(101, 2));
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno LIMIT 2"), want(1, 2));
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno LIMIT 2 OFFSET 5"), want(6, 2));
    // Past the last key: nothing.
    assert!(keys(&mut s, &format!("SELECT partno FROM partdb.part WHERE partno > 'P{PARTS:05}' ORDER BY partno LIMIT 5")).is_empty());
}

#[test]
fn bounds_from_above_and_between_cut_the_walk() {
    let mut s = session("bounds", Runtime::ASCII_LE);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno < 'P00004' ORDER BY partno"), want(1, 3));
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno <= 'P00004' ORDER BY partno"), want(1, 4));
    let between = "SELECT partno FROM partdb.part WHERE partno BETWEEN 'P00500' AND 'P00503' ORDER BY partno";
    assert_eq!(keys(&mut s, between), want(500, 4));
    let n = examined(&mut s, between);
    assert!(n < 50, "{n} entries: BETWEEN reads its range, not the table");
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > 'P00998' AND partno < 'P01000' ORDER BY partno"), want(999, 1));
}

#[test]
fn descending_and_unordered_reads_still_return_what_sql_defines() {
    let mut s = session("desc", Runtime::ASCII_LE);
    let top = keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno DESC LIMIT 3");
    assert_eq!(top, vec![format!("P{PARTS:05}"), format!("P{:05}", PARTS - 1), format!("P{:05}", PARTS - 2)]);
}

#[test]
fn ebcdic_keys_are_sorted_by_the_statement() {
    // In EBCDIC a digit sorts above a letter, so the stored bytes are not the text's order:
    // the statement reads everything and sorts, and the result is SQL's.
    let mut s = session("ebcdic", Runtime::EBCDIC);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > 'P00100' ORDER BY partno LIMIT 5"), want(101, 5));
}

fn session_raw(tag: &str, rt: Runtime, raw_keys: &[[u8; 6]]) -> Session {
    let d = std::env::temp_dir().join(format!("oliviadb-sql-keyorder-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut sys = System::open(oliviadb_core::vfs::OsVfs::arc(), d.to_str().unwrap(), oliviadb_core::Options::default()).unwrap();
    sys.define_dbd(DBD).unwrap();
    sys.define_psb(LOADER).unwrap();
    let mut prog = sys.schedule("PARTLOAD", rt).unwrap();
    let mut mask = vec![0u8; prog.mask_len(PcbRef::Db(0))];
    prog.init_mask(PcbRef::Db(0), &mut mask);
    let (func, ssa) = (rt.charset.encode(b"ISRT"), rt.charset.encode(b"PART     "));
    let desc = rt.charset.encode(b"X             ");
    for k in raw_keys {
        let mut io = Vec::with_capacity(20);
        io.extend_from_slice(k);
        io.extend_from_slice(&desc);
        let st = prog.call(&mut sys, &func, PcbRef::Db(0), &mut mask, &mut io, &[ssa.as_slice()]);
        assert_eq!(st, Status::OK, "{k:?}: {:?}", prog.last_error());
    }
    prog.sync_point(&mut sys).unwrap();
    drop(prog);
    let src = Arc::new(oliviadb_dli_view::replica::ReplicaSource::new(Arc::new(Mutex::new(sys)), &["PARTDB"], rt).unwrap());
    let psb = AgentPsb::parse(REPORTS).unwrap();
    let (tables, data) = oliviadb_sql::data::dli_session(src, &psb, Default::default(), [7; 32], None).unwrap();
    Session::with_data(tables, data, Limits::default())
}

#[test]
fn control_character_keys_keep_sql_order_and_bounds() {
    // Format-1 path keys (`spec/path-keys.md`, "# Hierarchical path keys, format 1",
    // "## Components" and "## Order") store sequence fields as raw fixed-width bytes compared
    // bytewise, never normalized. A key containing a control character below 0x20 (such as tab
    // 0x09 in "A\t    ") or in 0x7F..=0x9F sorts in raw byte order differently from its SQL
    // character(n) / x:<HEX> order.
    let mut s = session_raw("ctrl-keys", Runtime::ASCII_LE, &[*b"z     ", *b"P00001", *b"A     ", *b"A\t    ", *b"\x01     ", *b"\x80     "]);
    let all = vec![
        "A     ".to_string(),
        "P00001".to_string(),
        "x:012020202020".to_string(),
        "x:410920202020".to_string(),
        "x:802020202020".to_string(),
        "z     ".to_string(),
    ];
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno"), all);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno LIMIT 1"), vec!["A     "]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno LIMIT 3"), all[..3]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > 'A' ORDER BY partno"), all[1..]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > 'P00001' ORDER BY partno LIMIT 4"), all[2..]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno < 'z' ORDER BY partno"), all[..5]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno BETWEEN 'A' AND 'y' ORDER BY partno"), all[..5]);
}

#[test]
fn control_character_bounds_on_printable_keys_keep_sql_order() {
    let mut s = session_raw("ctrl-bounds", Runtime::ASCII_LE, &[*b"A     ", *b"A!    ", *b"B     "]);
    // In SQL character(6), trailing blanks are disregarded (PostgreSQL 16 doc 8.3): "A" < "A\t".
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno < 'A\t' ORDER BY partno"), vec!["A     "]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno <= 'A\t' ORDER BY partno"), vec!["A     "]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > 'A\t' ORDER BY partno LIMIT 2"), vec!["A!    ", "B     "]);
    // A literal starting with "x:" is compared as text, not decoded as hex bytes.
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno < 'x:410920202020' ORDER BY partno"), vec!["A     ", "A!    ", "B     "]);
}

#[test]
fn ebcdic_bounds_do_not_drop_letters_below_digits() {
    let mut k0 = [0u8; 6];
    let mut kp = [0u8; 6];
    k0.copy_from_slice(&Runtime::EBCDIC.charset.encode(b"000001"));
    kp.copy_from_slice(&Runtime::EBCDIC.charset.encode(b"P00001"));
    let mut s = session_raw("ebcdic-bounds", Runtime::EBCDIC, &[k0, kp]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > '000001' ORDER BY partno"), vec!["P00001"]);
}

#[test]
fn x_prefix_key_and_reopen_keep_sql_order() {
    let d = std::env::temp_dir().join(format!("oliviadb-sql-keyorder-{}-reopen", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    {
        let mut sys = System::open(oliviadb_core::vfs::OsVfs::arc(), d.to_str().unwrap(), oliviadb_core::Options::default()).unwrap();
        sys.define_dbd(DBD).unwrap();
        sys.define_psb(LOADER).unwrap();
        let mut prog = sys.schedule("PARTLOAD", Runtime::ASCII_LE).unwrap();
        let mut mask = vec![0u8; prog.mask_len(PcbRef::Db(0))];
        prog.init_mask(PcbRef::Db(0), &mut mask);
        for k in [b"A     ", b"A\t    ", b"x:8000", b"x;0000"] {
            let mut io = Vec::with_capacity(20);
            io.extend_from_slice(k);
            io.extend_from_slice(b"X             ");
            let st = prog.call(&mut sys, b"ISRT", PcbRef::Db(0), &mut mask, &mut io, &[b"PART     ".as_slice()]);
            assert_eq!(st, Status::OK);
        }
        prog.sync_point(&mut sys).unwrap();
    }
    // Reopen from disk: the persisted knonplain: marker still guards ORDER BY and WHERE bounds.
    let mut sys = System::open(oliviadb_core::vfs::OsVfs::arc(), d.to_str().unwrap(), oliviadb_core::Options::default()).unwrap();
    sys.define_dbd(DBD).unwrap();
    let src = Arc::new(oliviadb_dli_view::replica::ReplicaSource::new(Arc::new(Mutex::new(sys)), &["PARTDB"], Runtime::ASCII_LE).unwrap());
    let psb = AgentPsb::parse(REPORTS).unwrap();
    let (tables, data) = oliviadb_sql::data::dli_session(src, &psb, Default::default(), [7; 32], None).unwrap();
    let mut s = Session::with_data(tables, data, Limits::default());
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno LIMIT 1"), vec!["A     "]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno < 'x:8000' ORDER BY partno"), vec!["A     ", "x:410920202020", "x:783A38303030"]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn sorted_bulk_load_with_control_char_key_keeps_sql_order() {
    let d = std::env::temp_dir().join(format!("oliviadb-sql-keyorder-{}-bulk", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let mut sys = System::open(oliviadb_core::vfs::OsVfs::arc(), d.to_str().unwrap(), oliviadb_core::Options::default()).unwrap();
    sys.define_dbd(DBD).unwrap();
    let st = sys.store("PARTDB").unwrap();
    let mut ld = sys.loader(&st, Runtime::ASCII_LE, &oliviadb_dli::unload::LoadOptions { sorted: Some(true), ..Default::default() }).unwrap();
    // Raw Format-1 order: 0x41 0x09 < 0x41 0x20.
    let rec = |k: &[u8; 6]| {
        let mut b = Vec::with_capacity(20);
        b.extend_from_slice(k);
        b.extend_from_slice(b"X             ");
        (0usize, b)
    };
    sys.load_chunk(&mut ld, vec![rec(b"A\t    "), rec(b"A     ")], None).unwrap();
    sys.finish_load(ld).unwrap();
    let src = Arc::new(oliviadb_dli_view::replica::ReplicaSource::new(Arc::new(Mutex::new(sys)), &["PARTDB"], Runtime::ASCII_LE).unwrap());
    let psb = AgentPsb::parse(REPORTS).unwrap();
    let (tables, data) = oliviadb_sql::data::dli_session(src, &psb, Default::default(), [7; 32], None).unwrap();
    let mut s = Session::with_data(tables, data, Limits::default());
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part ORDER BY partno LIMIT 1"), vec!["A     "]);
    assert_eq!(keys(&mut s, "SELECT partno FROM partdb.part WHERE partno > 'A' ORDER BY partno"), vec!["x:410920202020"]);
    let _ = std::fs::remove_dir_all(&d);
}
