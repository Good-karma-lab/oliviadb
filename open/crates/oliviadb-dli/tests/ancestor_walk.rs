// SPDX-License-Identifier: Apache-2.0
//! A qualified GN walk through three levels (`CUST(ST = A)`, `ACCT`, `TXN`) returns the
//! segments the hierarchic sequence gives, whatever happens to the ancestors it has looked at:
//! the parentage of every result is checked against the data as it is at the call.
//!
//! Expectations come from the manual's rules and the data the test loads, never from a run:
//! * a GN with several SSAs returns the next segment of the last SSA's type after the current
//!   position in hierarchic sequence whose ancestors satisfy the SSAs of their levels, and GB
//!   after the last (Application Programming APIs, SC19-3647-04, "GN/GHN call", PDF p.27;
//!   Messages and Codes, Volume 4, GC19-4243-03, "GB");
//! * a program reads what other programs have committed and not what they have not
//!   (program isolation: IMS 15 Database Administration, SC27-6784-00, chapter 15);
//! * a program's own REPL, DLET and ISRT are seen by its next call (REPL: the segment must
//!   have been retrieved with a get hold call, Application Programming APIs, "REPL call").
//!
//! Every result's I/O area is the TXN's key then the customer's and the account's digit, so a
//! result names the path it was found under.

use oliviadb_core::Options;
use oliviadb_core::sim::SimVfs;
use oliviadb_dli::{PcbRef, Program, Runtime, Status, System};

const DBD: &str = "         DBD   NAME=ANDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=CUST,PARENT=0,BYTES=4
         FIELD NAME=(CK,SEQ,U),BYTES=2,START=1
         FIELD NAME=ST,BYTES=1,START=3
         SEGM  NAME=ACCT,PARENT=CUST,BYTES=4
         FIELD NAME=(AK,SEQ,U),BYTES=2,START=1
         SEGM  NAME=TXN,PARENT=ACCT,BYTES=4
         FIELD NAME=(TK,SEQ,U),BYTES=2,START=1
";
const PSB: &str = "         PCB   TYPE=DB,DBDNAME=ANDB,PROCOPT=A,KEYLEN=6
         SENSEG NAME=CUST,PARENT=0
         SENSEG NAME=ACCT,PARENT=CUST
         SENSEG NAME=TXN,PARENT=ACCT
         PSBGEN LANG=COBOL,PSBNAME=ANPSB,CMPAT=YES
";
const RT: Runtime = Runtime::ASCII_BE;

struct Prog {
    p: Program,
    mask: Vec<u8>,
}

impl Prog {
    fn new(sys: &mut System) -> Prog {
        let p = sys.schedule("ANPSB", RT).unwrap();
        let mut mask = vec![0u8; p.mask_len(PcbRef::Db(0))];
        p.init_mask(PcbRef::Db(0), &mut mask);
        Prog { p, mask }
    }
    fn call(&mut self, sys: &mut System, func: &[u8; 4], io: &mut [u8], ssas: &[&[u8]]) -> Status {
        self.p.call(sys, func, PcbRef::Db(0), &mut self.mask, io, ssas)
    }
}

fn cust(c: u8) -> Vec<u8> {
    format!("CUST    (CK      = 0{c})").into_bytes()
}
fn acct(a: u8) -> Vec<u8> {
    format!("ACCT    (AK      = A{a})").into_bytes()
}

fn isrt_cust(sys: &mut System, p: &mut Prog, c: u8, st: char) {
    let mut io = format!("0{c}{st} ").into_bytes();
    assert_eq!(p.call(sys, b"ISRT", &mut io, &[b"CUST    "]), Status::OK);
}
fn isrt_acct(sys: &mut System, p: &mut Prog, c: u8, a: u8) {
    let mut io = format!("A{a}  ").into_bytes();
    assert_eq!(p.call(sys, b"ISRT", &mut io, &[&cust(c), b"ACCT    "]), Status::OK);
}
fn isrt_txn(sys: &mut System, p: &mut Prog, c: u8, a: u8, t: u8) {
    let mut io = format!("T{t}{c}{a}").into_bytes();
    assert_eq!(p.call(sys, b"ISRT", &mut io, &[&cust(c), &acct(a), b"TXN     "]), Status::OK);
}

/// Customers 1 and 2 (status A) and 3 (status B), each with accounts 1 and 2, each with
/// transactions T1 and T2.
fn load() -> System {
    let mut sys = System::open(SimVfs::new(9), "an", Options::tiny()).unwrap();
    sys.define_dbd(DBD).unwrap();
    sys.define_psb(PSB).unwrap();
    let mut p = Prog::new(&mut sys);
    for (c, st) in [(1u8, 'A'), (2, 'A'), (3, 'B')] {
        isrt_cust(&mut sys, &mut p, c, st);
        for a in 1..=2 {
            isrt_acct(&mut sys, &mut p, c, a);
            for t in 1..=2 {
                isrt_txn(&mut sys, &mut p, c, a, t);
            }
        }
    }
    p.p.sync_point(&mut sys).unwrap();
    sys
}

const WALK: [&[u8]; 3] = [b"CUST    (ST      = A)", b"ACCT    ", b"TXN     "];

fn walk(sys: &mut System, r: &mut Prog) -> Option<String> {
    let mut io = vec![b' '; 16];
    match r.call(sys, b"GN  ", &mut io, &WALK) {
        Status::OK => Some(String::from_utf8_lossy(&io[..4]).to_string()),
        s => {
            assert_eq!(s, Status::GB, "the walk ends with GB");
            None
        }
    }
}

fn walk_all(sys: &mut System, r: &mut Prog) -> Vec<String> {
    let mut v = vec![];
    while let Some(s) = walk(sys, r) {
        v.push(s);
        assert!(v.len() < 100);
    }
    v
}

#[test]
fn an_untouched_walk_is_the_hierarchic_sequence() {
    let mut sys = load();
    let mut r = Prog::new(&mut sys);
    assert_eq!(walk_all(&mut sys, &mut r), ["T111", "T211", "T112", "T212", "T121", "T221", "T122", "T222"]);
}

#[test]
fn another_programs_commits_between_calls_are_seen_by_the_walk() {
    let mut sys = load();
    let mut r = Prog::new(&mut sys);
    assert_eq!(walk(&mut sys, &mut r).as_deref(), Some("T111"));
    assert_eq!(walk(&mut sys, &mut r).as_deref(), Some("T211"));
    // Another program: customer 2 turns B (its transactions no longer qualify), customer 3
    // turns A, a transaction T0 is inserted under 3/A1, account 2 of customer 3 is deleted
    // with its transactions, and customer 4 (A) is inserted with an account and a transaction.
    let mut w = Prog::new(&mut sys);
    let mut io = vec![b' '; 16];
    assert_eq!(w.call(&mut sys, b"GHU ", &mut io, &[&cust(2)]), Status::OK);
    io[..4].copy_from_slice(b"02B ");
    assert_eq!(w.call(&mut sys, b"REPL", &mut io, &[]), Status::OK);
    assert_eq!(w.call(&mut sys, b"GHU ", &mut io, &[&cust(3)]), Status::OK);
    io[..4].copy_from_slice(b"03A ");
    assert_eq!(w.call(&mut sys, b"REPL", &mut io, &[]), Status::OK);
    isrt_txn(&mut sys, &mut w, 3, 1, 0);
    assert_eq!(w.call(&mut sys, b"GHU ", &mut io, &[&cust(3), &acct(2)]), Status::OK);
    assert_eq!(w.call(&mut sys, b"DLET", &mut io, &[]), Status::OK);
    isrt_cust(&mut sys, &mut w, 4, 'A');
    isrt_acct(&mut sys, &mut w, 4, 1);
    isrt_txn(&mut sys, &mut w, 4, 1, 1);
    w.p.sync_point(&mut sys).unwrap();
    // The rest of customer 1 (account 2), then 3 (T0 first: hierarchic sequence), then 4.
    assert_eq!(walk_all(&mut sys, &mut r), ["T112", "T212", "T031", "T131", "T231", "T141"]);
}

#[test]
fn the_programs_own_update_of_an_ancestor_is_seen_by_its_next_call() {
    let mut sys = load();
    let mut r = Prog::new(&mut sys);
    assert_eq!(walk(&mut sys, &mut r).as_deref(), Some("T111"));
    assert_eq!(walk(&mut sys, &mut r).as_deref(), Some("T211"));
    // The program turns customer 1 to B itself: the walk leaves it for customer 2.
    let mut io = vec![b' '; 16];
    assert_eq!(r.call(&mut sys, b"GHU ", &mut io, &[&cust(1)]), Status::OK);
    io[..4].copy_from_slice(b"01B ");
    assert_eq!(r.call(&mut sys, b"REPL", &mut io, &[]), Status::OK);
    assert_eq!(walk_all(&mut sys, &mut r), ["T121", "T221", "T122", "T222"]);
}

#[test]
fn twins_of_an_account_after_the_program_inserts_and_deletes_its_own() {
    let mut sys = load();
    let mut r = Prog::new(&mut sys);
    assert_eq!(walk(&mut sys, &mut r).as_deref(), Some("T111"));
    // The program inserts a twin transaction after the one it has, deletes the next one of its
    // account, and turns the second account's customer around: every result names the data as
    // it is.
    isrt_txn(&mut sys, &mut r, 1, 1, 3);
    let mut io = vec![b' '; 16];
    assert_eq!(r.call(&mut sys, b"GHU ", &mut io, &[&cust(1), &acct(1), b"TXN     (TK      = T2)"]), Status::OK);
    assert_eq!(r.call(&mut sys, b"DLET", &mut io, &[]), Status::OK);
    // Position is gone with the DLET (it is on the deleted T2): the next GN goes on from T2's
    // place in the hierarchic sequence, to T3 then the second account.
    assert_eq!(walk_all(&mut sys, &mut r), ["T311", "T112", "T212", "T121", "T221", "T122", "T222"]);
}

#[test]
fn a_restarted_walk_does_not_use_what_was_read_before_another_program_committed() {
    let mut sys = load();
    let mut r = Prog::new(&mut sys);
    let got: Vec<_> = (0..5).map(|_| walk(&mut sys, &mut r).unwrap()).collect();
    assert_eq!(got, ["T111", "T211", "T112", "T212", "T121"]);
    // The program is on customer 2; customer 1, which its walk looked at, turns B in another
    // program's committed unit of work.
    let mut w = Prog::new(&mut sys);
    let mut io = vec![b' '; 16];
    assert_eq!(w.call(&mut sys, b"GHU ", &mut io, &[&cust(1)]), Status::OK);
    io[..4].copy_from_slice(b"01B ");
    assert_eq!(w.call(&mut sys, b"REPL", &mut io, &[]), Status::OK);
    w.p.sync_point(&mut sys).unwrap();
    // A GU starts from the top: customer 1 no longer qualifies, the first result is customer 2's.
    let mut io = vec![b' '; 16];
    assert_eq!(r.call(&mut sys, b"GU  ", &mut io, &WALK), Status::OK);
    assert_eq!(&io[..4], b"T121");
}
