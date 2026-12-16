// SPDX-License-Identifier: Apache-2.0
//! Complexity regressions for delete-heavy workloads (issue #368; #12 and #365 were two of
//! this class). Work is counted, not timed: `iterator_work::visits()` is the number of
//! committed keys and overlay entries the iterators examine. Two kinds of bound, each checked
//! at two sizes sixteen times apart and generous (several times what the code needs):
//!
//! * a call that does not cross the deleted entries (a GU of a live key, of a deleted root, a
//!   GU of the last twin) costs a constant, whatever was deleted;
//! * a walk over the live segments that steps over the deleted ones costs a linear amount, so
//!   the total is at most a constant per live call plus a constant per deleted segment. A
//!   quadratic path (each call stepping over the same deleted entries again) breaks it.
//!
//! A GU of a deleted twin key under a parent (status GE) is bounded in `twin_gu_after_delete.rs`.
//!
//! The expected DL/I results come from the IBM IMS Application Programming APIs manual (GU,
//! GN, GNP, GHU, DLET: a deleted segment is not found, and GN steps over the gap to the next
//! segment in hierarchic sequence); the work bounds are design limits, not measurements of another system.

use oliviadb_core::{Options, iterator_work, sim::SimVfs};
use oliviadb_dli::{PcbRef, Program, Runtime, Status, System};

const PART: &[u8] = b"PART     ";
const ITEM: &[u8] = b"ITEM     ";

fn setup(access: &str) -> (System, Program) {
    let mut sys = System::open(SimVfs::new(368), "dw", Options::default()).unwrap();
    sys.define_dbd(&format!(
        "         DBD   NAME=PARTDB,ACCESS=({access}){}
         SEGM  NAME=PART,PARENT=0,BYTES=20
         FIELD NAME=(PARTKEY,SEQ,U),BYTES=8,START=1
         SEGM  NAME=ITEM,PARENT=PART,BYTES=20
         FIELD NAME=(IKEY,SEQ,U),BYTES=8,START=1
",
        if access.starts_with("HDAM") { ",RMNAME=(OLVHASH1,2,5,100)" } else { "" }
    ))
    .unwrap();
    sys.define_psb(
        "         PCB   TYPE=DB,DBDNAME=PARTDB,PROCOPT=A,KEYLEN=16
         SENSEG NAME=PART,PARENT=0
         SENSEG NAME=ITEM,PARENT=PART
         PSBGEN LANG=COBOL,PSBNAME=PARTPSB,CMPAT=YES
",
    )
    .unwrap();
    let p = sys.schedule("PARTPSB", Runtime::ASCII_LE).unwrap();
    (sys, p)
}

/// One call; returns its status, the I/O area and the iterator visits it cost.
fn call(p: &mut Program, sys: &mut System, f: &[u8], ssas: &[&[u8]], area: &[u8]) -> (Status, [u8; 20], usize) {
    let mut io = [b' '; 20];
    io[..area.len()].copy_from_slice(area);
    let before = iterator_work::visits();
    let st = p.call(sys, f, PcbRef::Db(0), &mut [0; 40], &mut io, ssas);
    (st, io, iterator_work::visits() - before)
}

fn root(i: usize) -> String {
    format!("P{i:07}")
}

fn part_ssa(i: usize) -> String {
    format!("PART    (PARTKEY  ={})", root(i))
}

/// `n` roots with `items` ITEMs each, the roots in hash-scattered order of insertion for the
/// second kind of key order (HDAM places them by the randomizer whatever the insert order).
fn load(sys: &mut System, p: &mut Program, n: usize, items: usize, scattered: bool) {
    for j in 0..n {
        let i = if scattered { (j * 7919) % n } else { j };
        assert_eq!(call(p, sys, b"ISRT", &[PART], root(i).as_bytes()).0, Status::OK);
        for k in 0..items {
            assert_eq!(call(p, sys, b"ISRT", &[part_ssa(i).as_bytes(), ITEM], format!("I{k:07}").as_bytes()).0, Status::OK);
        }
    }
    p.sync_point(sys).unwrap();
}

fn delete_root(sys: &mut System, p: &mut Program, i: usize) {
    let (st, io, _) = call(p, sys, b"GHU ", &[part_ssa(i).as_bytes()], b"");
    assert_eq!(st, Status::OK);
    assert_eq!(call(p, sys, b"DLET", &[], &io).0, Status::OK);
}

const ACCESS: [&str; 2] = ["HIDAM,VSAM", "HDAM,VSAM"];

/// What a scenario cost: the most visits of one call that does not cross the deleted entries,
/// the visits of the walk that does, and the number of live calls plus deleted segments.
struct Cost {
    point: usize,
    walk: usize,
    size: usize,
}

/// A walk that steps over deleted segments: at most this many visits per live call and per
/// deleted segment, and a few for the call that starts it. Measured: about 2 and 4; the unfixed
/// quadratic cases of #12 and #365 were many times that already at these sizes.
fn walk_bound(c: &Cost) -> usize {
    10 * c.size + 100
}

/// Delete a key range of roots (with their dependents), then read across the gap: GUs on keys
/// inside, before and after it, and an unqualified GN walk through every live segment.
fn range_then_read(access: &str, n: usize, commit_deletes: bool) -> Cost {
    let (mut sys, mut p) = setup(access);
    load(&mut sys, &mut p, n, 2, access.starts_with("HDAM"));
    let (lo, hi) = (n / 8, n - n / 8);
    for i in lo..hi {
        delete_root(&mut sys, &mut p, i);
    }
    if commit_deletes {
        p.sync_point(&mut sys).unwrap();
    }
    let mut point = 0;
    for (i, want) in [(lo, Status::GE), ((lo + hi) / 2, Status::GE), (lo - 1, Status::OK), (hi, Status::OK)] {
        let (st, _, v) = call(&mut p, &mut sys, b"GU  ", &[part_ssa(i).as_bytes()], b"");
        assert_eq!(st, want, "GU {i}");
        point = point.max(v);
    }
    // The live count is n - (hi - lo) roots with two items each; HDAM visits the roots in the
    // randomizer's order, so only the count is fixed.
    let live = (n - (hi - lo)) * 3;
    let mut walk = call(&mut p, &mut sys, b"GU  ", &[PART], b"").2;
    let mut seen = 1;
    loop {
        let (st, _, v) = call(&mut p, &mut sys, b"GN  ", &[], b"");
        walk += v;
        if st == Status::GB {
            break;
        }
        // OK, or GA/GK: a segment was returned and the call crossed a level.
        assert!(st == Status::OK || st == Status::GA || st == Status::GK, "GN {st:?}");
        seen += 1;
    }
    assert_eq!(seen, live);
    p.sync_point(&mut sys).unwrap();
    Cost { point, walk, size: live + 3 * (hi - lo) }
}

#[test]
fn reading_across_a_deleted_range_costs_a_constant_per_call_and_a_linear_walk() {
    for access in ACCESS {
        for commit in [false, true] {
            let (small, large) = (range_then_read(access, 64, commit), range_then_read(access, 1024, commit));
            eprintln!(
                "range {access} commit={commit}: point {}/{}, walk {}/{} (size {}/{})",
                small.point, large.point, small.walk, large.walk, small.size, large.size
            );
            let at = format!("{access} commit={commit}");
            assert!(
                large.point <= 64 && large.point <= small.point + 16,
                "{at}: a call outside the gap visited {} keys ({} with 64 roots)",
                large.point,
                small.point
            );
            assert!(
                small.walk <= walk_bound(&small) && large.walk <= walk_bound(&large),
                "{at}: walk {}/{} visits for {}/{}",
                small.walk,
                large.walk,
                small.size,
                large.size
            );
        }
    }
}

/// Delete most of the twins under one parent (all but the last three), then GU the parent and
/// the last twin and walk the rest with GNP and on to the next root.
fn twins_then_walk(access: &str, twins: usize, commit_deletes: bool) -> Cost {
    let (mut sys, mut p) = setup(access);
    assert_eq!(call(&mut p, &mut sys, b"ISRT", &[PART], root(0).as_bytes()).0, Status::OK);
    for k in 0..twins {
        assert_eq!(call(&mut p, &mut sys, b"ISRT", &[part_ssa(0).as_bytes(), ITEM], format!("I{k:07}").as_bytes()).0, Status::OK);
    }
    assert_eq!(call(&mut p, &mut sys, b"ISRT", &[PART], root(1).as_bytes()).0, Status::OK);
    p.sync_point(&mut sys).unwrap();
    for k in 0..twins - 3 {
        let ssa = format!("ITEM    (IKEY     =I{k:07})");
        let (st, io, _) = call(&mut p, &mut sys, b"GHU ", &[part_ssa(0).as_bytes(), ssa.as_bytes()], b"");
        assert_eq!(st, Status::OK);
        assert_eq!(call(&mut p, &mut sys, b"DLET", &[], &io).0, Status::OK);
    }
    if commit_deletes {
        p.sync_point(&mut sys).unwrap();
    }
    let mut point = 0;
    let last = format!("ITEM    (IKEY     =I{:07})", twins - 1);
    for (ssas, want) in [(vec![part_ssa(0)], Status::OK), (vec![part_ssa(0), last], Status::OK)] {
        let ssas: Vec<&[u8]> = ssas.iter().map(|s| s.as_bytes()).collect();
        let (st, _, v) = call(&mut p, &mut sys, b"GU  ", &ssas, b"");
        assert_eq!(st, want);
        point = point.max(v);
    }
    // Back to the parent, then the twins that are left.
    let mut walk = call(&mut p, &mut sys, b"GU  ", &[part_ssa(0).as_bytes()], b"").2;
    let mut seen = vec![];
    loop {
        let (st, io, v) = call(&mut p, &mut sys, b"GNP ", &[ITEM], b"");
        walk += v;
        if st != Status::OK {
            assert_eq!(st, Status::GE);
            break;
        }
        seen.push(String::from_utf8_lossy(&io[..8]).into_owned());
    }
    let want: Vec<String> = (twins - 3..twins).map(|k| format!("I{k:07}")).collect();
    assert_eq!(seen, want);
    // The next root is reached past the deleted twins of the first (HDAM: roots follow the
    // randomizer, so only HIDAM fixes which root comes next).
    let (st, io, v) = call(&mut p, &mut sys, b"GN  ", &[PART], b"");
    if !access.starts_with("HDAM") {
        assert_eq!((st, &io[..8]), (Status::OK, root(1).as_bytes()));
    }
    walk += v;
    p.sync_point(&mut sys).unwrap();
    Cost { point, walk, size: 8 + twins }
}

#[test]
fn walking_the_twins_left_after_deleting_most_of_them_is_linear_in_what_was_deleted() {
    for access in ACCESS {
        for commit in [false, true] {
            let (small, large) = (twins_then_walk(access, 64, commit), twins_then_walk(access, 1024, commit));
            eprintln!(
                "twins {access} commit={commit}: point {}/{}, walk {}/{} (size {}/{})",
                small.point, large.point, small.walk, large.walk, small.size, large.size
            );
            let at = format!("{access} commit={commit}");
            assert!(
                large.point <= 64 && large.point <= small.point + 16,
                "{at}: a call outside the gap visited {} keys ({} with 64 twins)",
                large.point,
                small.point
            );
            assert!(
                small.walk <= walk_bound(&small) && large.walk <= walk_bound(&large),
                "{at}: walk {}/{} visits for {}/{}",
                small.walk,
                large.walk,
                small.size,
                large.size
            );
        }
    }
}

/// Delete every root, then load again with each root read back by GU on its key and GNP
/// through its items: the reload costs a constant per call, as the first load does (#12, #365).
fn reload_after_delete_all(access: &str, n: usize) -> (usize, usize) {
    let (mut sys, mut p) = setup(access);
    let scattered = access.starts_with("HDAM");
    load(&mut sys, &mut p, n, 3, scattered);
    for i in 0..n {
        delete_root(&mut sys, &mut p, i);
    }
    p.sync_point(&mut sys).unwrap();
    let mut visits = 0;
    let mut calls = 0;
    let mut run = |p: &mut Program, sys: &mut System, f: &[u8], ssas: &[&[u8]], area: &[u8], want: &[Status]| {
        let (st, _, v) = call(p, sys, f, ssas, area);
        assert!(want.contains(&st), "{} {st:?}", String::from_utf8_lossy(f));
        visits += v;
        calls += 1;
    };
    for j in 0..n {
        let i = if scattered { (j * 7919) % n } else { j };
        run(&mut p, &mut sys, b"ISRT", &[PART], root(i).as_bytes(), &[Status::OK]);
        for k in 0..3 {
            run(&mut p, &mut sys, b"ISRT", &[part_ssa(i).as_bytes(), ITEM], format!("I{k:07}").as_bytes(), &[Status::OK]);
        }
        run(&mut p, &mut sys, b"GU  ", &[part_ssa(i).as_bytes(), ITEM], b"", &[Status::OK]);
        run(&mut p, &mut sys, b"GU  ", &[part_ssa(i).as_bytes()], b"", &[Status::OK]);
        for _ in 0..3 {
            run(&mut p, &mut sys, b"GNP ", &[ITEM], b"", &[Status::OK]);
        }
    }
    p.sync_point(&mut sys).unwrap();
    (visits, calls)
}

#[test]
fn reloading_after_deleting_every_root_costs_a_constant_per_call() {
    for access in ACCESS {
        let (small, large) = (reload_after_delete_all(access, 64), reload_after_delete_all(access, 1024));
        eprintln!("reload {access}: visits {}/{} for {}/{} calls", small.0, large.0, small.1, large.1);
        // About a visit per call needed; the quadratic code of #365 gave more than the size ratio.
        assert!(large.0 <= 8 * large.1 + 64, "{access}: {} visits for {} calls", large.0, large.1);
        assert!(large.0 * small.1 <= 4 * small.0.max(1) * large.1, "{access}: visits per call grew from {}/{} to {}/{}", small.0, small.1, large.0, large.1);
    }
}
