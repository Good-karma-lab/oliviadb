// SPDX-License-Identifier: Apache-2.0
//! `oliviadb_replace_records`, `oliviadb_export_records` (ABI 20; issue #366): a whole database
//! replaced in one atomic step, checked without a write, read back in hierarchic sequence, and
//! a program scheduled on the store sees the new content at its next call.
//! Expected statuses are the DL/I ones (Application Programming APIs, GU/GE); the all-or-nothing
//! rule is `System::replace_records`'s (oliviadb-dli tests/replace.rs).

use oliviadb_dli_ffi::*;
use std::ffi::{CStr, CString, c_char, c_int, c_void};

const DBD: &str = "         DBD   NAME=BANKDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=CUST,PARENT=0,BYTES=12
         FIELD NAME=(CUSTNO,SEQ,U),BYTES=6,START=1,TYPE=C
         SEGM  NAME=ACCT,PARENT=CUST,BYTES=8
         FIELD NAME=(ACCTNO,SEQ,U),BYTES=4,START=1,TYPE=C
         DBDGEN
         FINISH
         END
";
const PSB: &str = "         PCB   TYPE=DB,DBDNAME=BANKDB,PROCOPT=A,KEYLEN=10
         SENSEG NAME=CUST,PARENT=0
         SENSEG NAME=ACCT,PARENT=CUST
         PSBGEN LANG=COBOL,PSBNAME=BPSB,CMPAT=YES
         END
";

type Rec = (&'static str, Vec<u8>);

fn cust(n: u32) -> Rec {
    ("CUST", format!("C{n:05}NAME  ").into_bytes())
}
fn acct(a: u32) -> Rec {
    ("ACCT", format!("A{a:03}....").into_bytes())
}
fn content(n: u32) -> Vec<Rec> {
    (1..=n).flat_map(|i| [cust(i), acct(1), acct(2)]).collect()
}

unsafe extern "C" fn take(ctx: *mut c_void, seg: *const c_char, image: *const u8, len: usize) -> c_int {
    let out = unsafe { &mut *(ctx as *mut Vec<(String, Vec<u8>)>) };
    out.push((unsafe { CStr::from_ptr(seg) }.to_string_lossy().into_owned(), unsafe { std::slice::from_raw_parts(image, len) }.to_vec()));
    0
}

unsafe extern "C" fn stop(_: *mut c_void, _: *const c_char, _: *const u8, _: usize) -> c_int {
    1
}

fn replace(s: *mut OliviaDbSystem, db: &str, recs: &[Rec], check: bool) -> i64 {
    let db = CString::new(db).unwrap();
    let names: Vec<CString> = recs.iter().map(|r| CString::new(r.0).unwrap()).collect();
    let np: Vec<*const c_char> = names.iter().map(|n| n.as_ptr()).collect();
    let ip: Vec<*const u8> = recs.iter().map(|r| r.1.as_ptr()).collect();
    let lens: Vec<usize> = recs.iter().map(|r| r.1.len()).collect();
    unsafe { oliviadb_replace_records(s, db.as_ptr(), recs.len(), np.as_ptr(), ip.as_ptr(), lens.as_ptr(), 1, check as c_int) }
}

fn export(s: *mut OliviaDbSystem) -> Vec<Rec> {
    let db = CString::new("BANKDB").unwrap();
    let mut out: Vec<(String, Vec<u8>)> = vec![];
    let n = unsafe { oliviadb_export_records(s, db.as_ptr(), Some(take), &mut out as *mut _ as *mut c_void) };
    assert_eq!(n, out.len() as i64);
    out.into_iter().map(|(n, d)| (if n == "CUST" { "CUST" } else { "ACCT" }, d)).collect()
}

fn gu(p: *mut OliviaDbProgram, key: &str) -> (c_int, Vec<u8>) {
    let mut io = vec![b' '; 12];
    let ssa = format!("CUST    (CUSTNO   ={key})");
    let args = [OliviaDbArg { ptr: io.as_mut_ptr() as *mut c_void, len: 12 }, OliviaDbArg { ptr: ssa.as_ptr() as *mut c_void, len: ssa.len() }];
    let rc = unsafe { oliviadb_call(p, 1, b"GU  ".as_ptr() as *const c_void, std::ptr::null_mut(), 0, args.as_ptr(), 2) };
    (rc, io)
}

#[test]
fn replace_check_and_export() {
    assert!(oliviadb_abi_version() >= 20);
    let d = std::env::temp_dir().join(format!("oliviadb-records-abi-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let dir = CString::new(d.to_str().unwrap()).unwrap();
    let s = unsafe { oliviadb_open(dir.as_ptr(), 0) };
    assert!(!s.is_null());
    for t in [DBD, PSB] {
        assert_eq!(unsafe { oliviadb_define(s, t.as_ptr() as *const _, t.len()) }, 0);
    }
    assert_eq!(replace(s, "BANKDB", &content(3), false), 9);
    assert_eq!(export(s), content(3));
    // Checking writes nothing.
    assert_eq!(replace(s, "BANKDB", &content(7), true), 21);
    assert_eq!(export(s), content(3));
    // Invalid input (a duplicate unique key, an unknown segment, a dependent without a parent, an
    // unknown database) is refused with the old content in place.
    for bad in [vec![cust(1), cust(1)], vec![("NOSUCH", vec![b' '; 12])], vec![acct(1)]] {
        assert_eq!(replace(s, "BANKDB", &bad, false), -1);
        assert_eq!(replace(s, "BANKDB", &bad, true), -1);
        assert_eq!(export(s), content(3));
    }
    assert_eq!(replace(s, "NOSUCHDB", &content(1), false), -1);
    // A program scheduled before the replace sees the new content at its next call.
    let psb = CString::new("BPSB").unwrap();
    let p = unsafe { oliviadb_schedule(s, psb.as_ptr(), 1) };
    assert!(!p.is_null());
    assert_eq!(gu(p, "C00001").0, 0);
    assert_eq!(replace(s, "BANKDB", &[cust(7), acct(1)], false), 2);
    assert_eq!(gu(p, "C00001").0, (b'G' as c_int) << 8 | b'E' as c_int, "the old root is gone: GE");
    let (rc, io) = gu(p, "C00007");
    assert_eq!((rc, &io[..6]), (0, &b"C00007"[..]));
    assert_eq!(unsafe { oliviadb_terminate(p) }, 0);
    // The callback stops the walk: the call fails.
    let db = CString::new("BANKDB").unwrap();
    assert_eq!(unsafe { oliviadb_export_records(s, db.as_ptr(), Some(stop), std::ptr::null_mut()) }, -1);
    // An empty content empties the database.
    assert_eq!(replace(s, "BANKDB", &[], false), 0);
    assert_eq!(export(s), vec![]);
    unsafe { oliviadb_close(s) };
    let _ = std::fs::remove_dir_all(&d);
}
