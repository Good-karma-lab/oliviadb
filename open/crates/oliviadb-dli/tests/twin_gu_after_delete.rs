// SPDX-License-Identifier: Apache-2.0
//! Regression for the work of a GU on a twin key that was deleted (found by the complexity
//! tests, a sequel to #365): under one parent, a GU qualified on the key of a deleted twin must
//! not step over the deleted twins that follow it, call after call.

use oliviadb_core::{Options, iterator_work, sim::SimVfs};
use oliviadb_dli::{PcbRef, Program, Runtime, Status, System};

const ROOT: &[u8] = b"ROOT    (ID       =0001)";
const ITEM: &[u8] = b"ITEM    ";

fn setup() -> (System, Program) {
    let mut sys = System::open(SimVfs::new(366), "twin", Options::default()).unwrap();
    sys.define_dbd(
        "         DBD   NAME=TWINDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=ROOT,PARENT=0,BYTES=4
         FIELD NAME=(ID,SEQ,U),BYTES=4,START=1
         SEGM  NAME=ITEM,PARENT=ROOT,BYTES=8
         FIELD NAME=(SEQNO,SEQ,U),BYTES=8,START=1
",
    )
    .unwrap();
    sys.define_psb(
        "         PCB   TYPE=DB,DBDNAME=TWINDB,PROCOPT=A,KEYLEN=12
         SENSEG NAME=ROOT,PARENT=0
         SENSEG NAME=ITEM,PARENT=ROOT
         PSBGEN LANG=COBOL,PSBNAME=TWINPSB,CMPAT=YES
",
    )
    .unwrap();
    let p = sys.schedule("TWINPSB", Runtime::ASCII_LE).unwrap();
    (sys, p)
}

fn call(p: &mut Program, sys: &mut System, f: &[u8], ssas: &[&[u8]], io: &mut [u8]) -> Status {
    p.call(sys, f, PcbRef::Db(0), &mut [0; 40], io, ssas)
}

/// One root with `n` items, all but the last three deleted; `calls` GUs of the first deleted key.
/// Returns the iterator visits of the GUs.
fn gu_work(n: usize, calls: usize) -> usize {
    let (mut sys, mut p) = setup();
    assert_eq!(call(&mut p, &mut sys, b"ISRT", &[b"ROOT     "], &mut b"0001".to_owned()), Status::OK);
    for i in 0..n {
        assert_eq!(call(&mut p, &mut sys, b"ISRT", &[ROOT, ITEM], &mut format!("{i:08}").into_bytes()), Status::OK);
    }
    p.sync_point(&mut sys).unwrap();
    for i in 0..n - 3 {
        let q = format!("ITEM    (SEQNO    ={i:08})");
        let mut io = [0; 8];
        assert_eq!(call(&mut p, &mut sys, b"GHU ", &[ROOT, q.as_bytes()], &mut io), Status::OK);
        assert_eq!(call(&mut p, &mut sys, b"DLET", &[], &mut io), Status::OK);
    }
    p.sync_point(&mut sys).unwrap();
    let q = format!("ITEM    (SEQNO    ={:08})", 0);
    let before = iterator_work::visits();
    for _ in 0..calls {
        assert_eq!(call(&mut p, &mut sys, b"GU  ", &[ROOT, q.as_bytes()], &mut [0; 8]), Status::GE);
    }
    iterator_work::visits() - before
}

#[test]
fn gu_of_a_deleted_twin_does_not_step_over_the_deleted_twins_after_it() {
    // IMS Application Programming APIs, GU call: a qualified GU on a unique sequence key reads
    // the segment with that key or fails with GE; the work does not depend on how many twins
    // after the key were deleted.
    let (small, large) = (gu_work(40, 10), gu_work(400, 10));
    assert!(large <= small * 2 + 40, "10 GUs visited {small} keys with 40 twins, {large} with 400");
}
