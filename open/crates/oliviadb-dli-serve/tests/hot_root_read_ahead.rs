// SPDX-License-Identifier: Apache-2.0
//! Deterministic hot-root isolation tests for case (e) of issue 208: concurrent DL/I
//! transactions on sibling child branches (`BR_A`, `BR_B`) under ONE hot root record
//! (`R001`) while DL/I read-ahead/prefetch holders (`GN`, `GU`+`GNP`, `GHNP`) are active.
//!
//! Isolation rules (citing `spec/dli-programs.md` 1 & 3.6):
//!
//! * **Database-record locking (`LockLevel::Record`, the server's IMS program isolation,
//!   `spec/dli-programs.md` 1)**: a program locks the database record (`ROOT`) when it gets
//!   position in any segment of that record. Therefore:
//!   - a read-ahead holder positioned on an earlier root (`R000`) that prefetched `R001`
//!     holds `R001` *only* for its read-ahead (`spec/dli-programs.md` 3.6 "Isolation"): a
//!     writer on a child branch of `R001` triggers `DLI_TAKE_BACK` and proceeds without
//!     waiting in the lock table;
//!   - a reader already positioned on `R001` (including `GU R001` + `GNP` read-ahead of its
//!     dependents) owns the record lock on `R001`, so a writer on any sibling branch of
//!     `R001` waits until the reader moves off `R001` or commits.
//!
//! * **Segment-level locking (`LockLevel::Segment`, ancestors locked shared)**:
//!   - independent sibling branches (`BR_A` vs `BR_B`) under `R001` acquire shared locks on
//!     `R001` and distinct locks on their child segments, so they run concurrently without
//!     blocking each other;
//!   - a `GNP` or `GHNP` read-ahead holder positioned on `BR_A/A001` that prefetched
//!     `BR_B/B001` holds `B001` *only* for its read-ahead (`spec/dli-programs.md` 3.6): a
//!     writer on `BR_B/B001` triggers `DLI_TAKE_BACK` and commits with zero lock waits,
//!     while a writer on `BR_A/A001` (the reader's actual position) still waits;
//!   - a cyclic wait across `BR_A/A001` and `BR_B/B001` ends the predicted deadlock victim
//!     with `U0777` (`spec/dli-programs.md` 1) even while read-ahead holders are active.

use oliviadb_core::Options as DbOptions;
use oliviadb_core::sim::SimVfs;
use oliviadb_dli::system::LockLevel;
use oliviadb_dli::{Runtime, Status, System};
use oliviadb_dli_serve::{Batch, Called, Engine, Options, Scheduled};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DBD: &str = "         DBD   NAME=HOTDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=ROOT,PARENT=0,BYTES=12
         FIELD NAME=(RK,SEQ,U),BYTES=4,START=1
         SEGM  NAME=BR_A,PARENT=ROOT,BYTES=12
         FIELD NAME=(AK,SEQ,U),BYTES=4,START=1
         SEGM  NAME=BR_B,PARENT=ROOT,BYTES=12
         FIELD NAME=(BK,SEQ,U),BYTES=4,START=1
";

const PSB: &str = "         PCB   TYPE=DB,DBDNAME=HOTDB,PROCOPT=A,KEYLEN=8
         SENSEG NAME=ROOT,PARENT=0
         SENSEG NAME=BR_A,PARENT=ROOT
         SENSEG NAME=BR_B,PARENT=ROOT
         PCB   TYPE=DB,DBDNAME=HOTDB,PROCOPT=A,KEYLEN=8
         SENSEG NAME=ROOT,PARENT=0
         SENSEG NAME=BR_A,PARENT=ROOT
         SENSEG NAME=BR_B,PARENT=ROOT
         PSBGEN LANG=COBOL,PSBNAME=HOTPSB,CMPAT=YES
";

const RT: Runtime = Runtime::ASCII_BE;

fn engine(lock_level: LockLevel) -> Arc<Engine> {
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("olv-hotroot-ra-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hotdb.dbd"), DBD).unwrap();
    std::fs::write(dir.join("hotpsb.psb"), PSB).unwrap();
    let mut sys = System::open(SimVfs::new(42), "sys", DbOptions::default()).unwrap();
    sys.lock_level = lock_level;
    let e = Engine::new(sys, Options { libraries: vec![dir.clone()], ..Options::default() }).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let mut p = sched(&e);
    for r in 0..3 {
        let mut a = vec![format!("R{r:03}00000000").into_bytes(), b"ROOT     ".to_vec()];
        assert_eq!(call(&e, &mut p, 1, b"ISRT", &mut a).status, Status::OK);
        if r == 1 {
            for c in 1..=2 {
                let mut a = vec![format!("A{c:03}00000000").into_bytes(), q_root(1), b"BR_A     ".to_vec()];
                assert_eq!(call(&e, &mut p, 1, b"ISRT", &mut a).status, Status::OK);
                let mut b = vec![format!("B{c:03}00000000").into_bytes(), q_root(1), b"BR_B     ".to_vec()];
                assert_eq!(call(&e, &mut p, 1, b"ISRT", &mut b).status, Status::OK);
            }
        }
    }
    e.commit(&mut p, true, None).unwrap();
    e
}

fn sched(e: &Arc<Engine>) -> Scheduled {
    client(e).0
}

fn client(e: &Arc<Engine>) -> (Scheduled, Arc<AtomicUsize>, Arc<AtomicU64>) {
    let mut s = e.schedule("HOTPSB", RT, Batch::default()).unwrap();
    let given = Arc::new(AtomicUsize::new(0));
    let asked = Arc::new(AtomicU64::new(0));
    let (g, a, w) = (given.clone(), asked.clone(), Arc::downgrade(e));
    e.set_revoker(
        &mut s,
        Arc::new(move |r| {
            a.fetch_add(1, Ordering::SeqCst);
            let (n, w) = (g.load(Ordering::SeqCst), w.clone());
            std::thread::spawn(move || {
                if let Some(e) = w.upgrade() {
                    e.revoked(r, n);
                }
            });
        }),
    );
    (s, given, asked)
}

fn call(e: &Engine, p: &mut Scheduled, pcb: usize, f: &[u8], areas: &mut [Vec<u8>]) -> Called {
    e.call(p, f, pcb, None, areas, None).unwrap()
}

fn q_root(r: u64) -> Vec<u8> {
    format!("ROOT    (RK      = R{r:03})").into_bytes()
}

fn q_a(c: u64) -> Vec<u8> {
    format!("BR_A    (AK      = A{c:03})").into_bytes()
}

fn q_b(c: u64) -> Vec<u8> {
    format!("BR_B    (BK      = B{c:03})").into_bytes()
}

fn seg_io(prefix: char, c: u64, v: u64) -> Vec<u8> {
    format!("{prefix}{c:03}{v:08}").into_bytes()
}

fn seg_key(io: &[u8]) -> String {
    String::from_utf8_lossy(&io[..4]).to_string()
}

fn seg_val(io: &[u8]) -> u64 {
    String::from_utf8_lossy(&io[4..12]).trim().parse().unwrap()
}

fn waits(e: &Engine) -> u64 {
    e.read_system(|s| s.locks().waits_seen())
}

fn until_waits(e: &Engine, n: u64) {
    let t0 = Instant::now();
    while waits(e) < n {
        assert!(t0.elapsed() < Duration::from_secs(30), "expected wait count {n}, still {}", waits(e));
        std::thread::yield_now();
    }
}

fn spawn_answer<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx
}

fn within<T>(rx: &mpsc::Receiver<T>) -> T {
    rx.recv_timeout(Duration::from_secs(30)).expect("the call was not answered")
}

#[test]
fn e_record_level_prefetch_of_hot_root_beyond_position_revokes_without_waiting() {
    let e = engine(LockLevel::Record);
    let (mut r, given, asked) = client(&e);

    // R starts a GN root sweep at R000 and prefetches R001 (the hot root) and R002.
    // R has only been given R000 (given = 0), so R001 is held solely by read-ahead.
    let mut a = vec![vec![0u8; 12], b"ROOT     ".to_vec()];
    assert_eq!(call(&e, &mut r, 1, b"GN  ", &mut a).status, Status::OK);
    assert_eq!(seg_key(&a[0]), "R000");
    let ahead = e.read_ahead(&mut r, b"GN  ", 1, &a[0], &a[1..], 16, 1 << 20);
    assert!(ahead.len() >= 2, "expected R001 and R002 prefetched, got {}", ahead.len());
    given.store(0, Ordering::SeqCst);

    // W updates a child branch under the hot root R001: DLI_TAKE_BACK must revoke R's
    // prefetch of R001 so W commits immediately with 0 lock waits.
    let before = waits(&e);
    let e2 = e.clone();
    let t = spawn_answer(move || {
        let mut w = sched(&e2);
        let mut g = vec![vec![0u8; 12], q_root(1), q_a(1)];
        let c1 = call(&e2, &mut w, 1, b"GHU ", &mut g);
        let mut u = vec![seg_io('A', 1, 77)];
        let c2 = call(&e2, &mut w, 1, b"REPL", &mut u);
        e2.commit(&mut w, true, None).unwrap();
        (c1.status, c2.status)
    });
    assert_eq!(within(&t), (Status::OK, Status::OK));
    assert_eq!(waits(&e), before, "W waited for a record only held by R's read-ahead");
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    e.settle_ahead(&mut r, None);
    e.commit(&mut r, true, None).unwrap();
}

#[test]
fn e_record_level_positioned_reader_on_hot_root_blocks_sibling_branch_writer() {
    let e = engine(LockLevel::Record);
    let (mut r, given, _asked) = client(&e);

    // Under LockLevel::Record (spec/dli-programs.md 1), GU R001 + GNP read-ahead holds
    // R001 as R's actual database-record position, not merely read-ahead.
    let mut a = vec![vec![0u8; 12], q_root(1)];
    assert_eq!(call(&e, &mut r, 1, b"GU  ", &mut a).status, Status::OK);
    let ahead = e.read_ahead(&mut r, b"GU  ", 1, &a[0], &a[1..], 16, 1 << 20);
    assert!(ahead.len() >= 4, "expected all four children prefetched");
    given.store(0, Ordering::SeqCst);

    // W updates sibling branch BR_B/B001 under R001: under Record locking W MUST wait
    // until R moves off R001 or commits.
    let before = waits(&e);
    let e2 = e.clone();
    let t = spawn_answer(move || {
        let mut w = sched(&e2);
        let mut g = vec![vec![0u8; 12], q_root(1), q_b(1)];
        let c1 = call(&e2, &mut w, 1, b"GHU ", &mut g);
        let mut u = vec![seg_io('B', 1, 88)];
        let c2 = call(&e2, &mut w, 1, b"REPL", &mut u);
        e2.commit(&mut w, true, None).unwrap();
        (c1.status, c2.status)
    });
    until_waits(&e, before + 1);
    assert!(t.try_recv().is_err(), "under Record locking W must wait while R is positioned on R001");

    // Moving R off R001 (to R002) releases R's record lock on R001 and unblocks W.
    e.settle_ahead(&mut r, Some(0));
    let mut g2 = vec![vec![0u8; 12], q_root(2)];
    assert_eq!(call(&e, &mut r, 1, b"GU  ", &mut g2).status, Status::OK);
    assert_eq!(within(&t), (Status::OK, Status::OK));
    e.commit(&mut r, true, None).unwrap();
}

#[test]
fn e_segment_level_sibling_branch_prefetch_revokes_without_waiting() {
    let e = engine(LockLevel::Segment);
    let (mut r, given, asked) = client(&e);

    // R positions on R001/BR_A/A001 and prefetches A002, B001, B002 under the same root R001.
    // With given = 0, R actually holds only (R001 Share, A001 Share); B001 is read-ahead only.
    let mut g = vec![vec![0u8; 12], q_root(1)];
    assert_eq!(call(&e, &mut r, 1, b"GU  ", &mut g).status, Status::OK);
    let mut first = vec![vec![0u8; 12]];
    assert_eq!(call(&e, &mut r, 1, b"GNP ", &mut first).status, Status::OK);
    assert_eq!(seg_key(&first[0]), "A001");
    let ahead = e.read_ahead(&mut r, b"GNP ", 1, &first[0], &[], 16, 1 << 20);
    // Moving from BR_A to sibling segment type BR_B at the same level returns GK
    // (IMS Messages and Codes, Volume 4, "GK").
    assert_eq!(
        ahead.iter().filter(|x| matches!(x.called.status, Status::OK | Status::GK)).map(|x| (x.called.status, seg_key(&x.io))).collect::<Vec<_>>(),
        vec![(Status::OK, "A002".into()), (Status::GK, "B001".into()), (Status::OK, "B002".into())]
    );
    given.store(0, Ordering::SeqCst);

    // W1 updates sibling branch BR_B/B001: must revoke R's prefetch (DLI_TAKE_BACK) and
    // commit with ZERO lock waits!
    let before = waits(&e);
    let e2 = e.clone();
    let t1 = spawn_answer(move || {
        let mut w = sched(&e2);
        let mut g = vec![vec![0u8; 12], q_root(1), q_b(1)];
        let c1 = call(&e2, &mut w, 1, b"GHU ", &mut g);
        let mut u = vec![seg_io('B', 1, 91)];
        let c2 = call(&e2, &mut w, 1, b"REPL", &mut u);
        e2.commit(&mut w, true, None).unwrap();
        (c1.status, c2.status)
    });
    assert_eq!(within(&t1), (Status::OK, Status::OK));
    assert_eq!(waits(&e), before, "W1 on sibling branch BR_B/B001 waited for R's read-ahead");
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    // Contrast: W2 updating BR_A/A001 (where R IS positioned) MUST wait until R moves on.
    let e3 = e.clone();
    let t2 = spawn_answer(move || {
        let mut w = sched(&e3);
        let mut g = vec![vec![0u8; 12], q_root(1), q_a(1)];
        let c1 = call(&e3, &mut w, 1, b"GHU ", &mut g);
        e3.commit(&mut w, true, None).unwrap();
        c1.status
    });
    until_waits(&e, before + 1);
    assert!(t2.try_recv().is_err(), "W2 must wait for BR_A/A001 while R is positioned on it");

    // R settles its revoked read-ahead and walks forward: moving off A001 unblocks W2,
    // and reaching B001 observes W1's committed value 91 (never stale prefetched bytes).
    e.settle_ahead(&mut r, None);
    let mut seen = vec![];
    loop {
        let mut buf = vec![vec![0u8; 12]];
        let st = call(&e, &mut r, 1, b"GNP ", &mut buf).status;
        if !matches!(st, Status::OK | Status::GA | Status::GK) {
            break;
        }
        seen.push((seg_key(&buf[0]), seg_val(&buf[0])));
    }
    assert_eq!(within(&t2), Status::OK);
    assert_eq!(seen, vec![("A002".into(), 0), ("B001".into(), 91), ("B002".into(), 0)]);
    e.commit(&mut r, true, None).unwrap();
}

#[test]
fn e_segment_level_hold_walk_prefetch_on_sibling_branch_revokes_without_waiting() {
    let e = engine(LockLevel::Segment);
    let (mut r, given, asked) = client(&e);

    // R runs a GHNP hold-walk read-ahead under R001 (spec/dli-programs.md 3.6 "Hold walks").
    let mut g = vec![vec![0u8; 12], q_root(1)];
    assert_eq!(call(&e, &mut r, 1, b"GU  ", &mut g).status, Status::OK);
    let mut first = vec![vec![0u8; 12]];
    assert_eq!(call(&e, &mut r, 1, b"GHNP", &mut first).status, Status::OK);
    assert_eq!(seg_key(&first[0]), "A001");
    let ahead = e.read_ahead(&mut r, b"GHNP", 1, &first[0], &[], 16, 1 << 20);
    assert!(ahead.len() >= 3);
    given.store(0, Ordering::SeqCst);

    // W updates BR_B/B002 held only by R's GHNP read-ahead: must revoke without waiting.
    let before = waits(&e);
    let e2 = e.clone();
    let t = spawn_answer(move || {
        let mut w = sched(&e2);
        let mut g = vec![vec![0u8; 12], q_root(1), q_b(2)];
        let c1 = call(&e2, &mut w, 1, b"GHU ", &mut g);
        let mut u = vec![seg_io('B', 2, 55)];
        let c2 = call(&e2, &mut w, 1, b"REPL", &mut u);
        e2.commit(&mut w, true, None).unwrap();
        (c1.status, c2.status)
    });
    assert_eq!(within(&t), (Status::OK, Status::OK));
    assert_eq!(waits(&e), before, "W waited for a sibling branch only held by GHNP read-ahead");
    assert_eq!(asked.load(Ordering::SeqCst), 1);

    e.settle_ahead(&mut r, None);
    e.commit(&mut r, true, None).unwrap();
}

#[test]
fn e_segment_level_deadlock_across_sibling_branches_with_active_read_ahead_aborts_victim() {
    let e = engine(LockLevel::Segment);
    let (mut r, given, _asked) = client(&e);
    let mut p1 = sched(&e);
    let mut p2 = sched(&e);

    // P1 updates BR_A/A001 on PCB 1 (holds Exclusive on A001, Share on R001).
    let mut a1 = vec![vec![0u8; 12], q_root(1), q_a(1)];
    assert_eq!(call(&e, &mut p1, 1, b"GHU ", &mut a1).status, Status::OK);
    assert_eq!(call(&e, &mut p1, 1, b"REPL", &mut [seg_io('A', 1, 11)]).status, Status::OK);

    // P2 updates BR_B/B001 on PCB 1 (holds Exclusive on B001, Share on R001).
    let mut b1 = vec![vec![0u8; 12], q_root(1), q_b(1)];
    assert_eq!(call(&e, &mut p2, 1, b"GHU ", &mut b1).status, Status::OK);
    assert_eq!(call(&e, &mut p2, 1, b"REPL", &mut [seg_io('B', 1, 22)]).status, Status::OK);

    // R concurrently holds a GU R001 + GNP read-ahead (prefetch stops at held segments
    // without waiting, holding Share on R001 while active).
    let mut rg = vec![vec![0u8; 12], q_root(1)];
    assert_eq!(call(&e, &mut r, 1, b"GU  ", &mut rg).status, Status::OK);
    let _ahead = e.read_ahead(&mut r, b"GU  ", 1, &rg[0], &rg[1..], 16, 1 << 20);
    given.store(0, Ordering::SeqCst);

    // P1 requests BR_B/B001 on PCB 2 -> waits for P2.
    let before = waits(&e);
    let e1 = e.clone();
    let t1 = spawn_answer(move || {
        let mut g = vec![vec![0u8; 12], q_root(1), q_b(1)];
        let c = call(&e1, &mut p1, 2, b"GHU ", &mut g);
        let saw_b = seg_val(&g[0]);
        e1.commit(&mut p1, true, None).unwrap();
        (c.status, saw_b)
    });
    until_waits(&e, before + 1);

    // P2 requests BR_A/A001 on PCB 2 -> closes the wait-for cycle. Neither issued INIT
    // STATUS GROUPB, so requester P2 MUST be chosen as victim with U0777 (spec/dli-programs.md 1).
    let mut g2 = vec![vec![0u8; 12], q_root(1), q_a(1)];
    let c2 = call(&e, &mut p2, 2, b"GHU ", &mut g2);
    assert_eq!(c2.abend.as_deref(), Some("U0777"), "expected requester P2 to abort with U0777, got {c2:?}");

    // P2's rollback releases B001 (reverted to 0), so P1 proceeds, sees 0 (not P2's 22), and commits.
    assert_eq!(within(&t1), (Status::OK, 0));

    e.settle_ahead(&mut r, None);
    e.commit(&mut r, true, None).unwrap();

    // Final committed state: A001 = 11 (P1 committed), B001 = 0 (P2 rolled back).
    let mut check = sched(&e);
    let mut ca = vec![vec![0u8; 12], q_root(1), q_a(1)];
    assert_eq!(call(&e, &mut check, 1, b"GU  ", &mut ca).status, Status::OK);
    assert_eq!(seg_val(&ca[0]), 11);
    let mut cb = vec![vec![0u8; 12], q_root(1), q_b(1)];
    assert_eq!(call(&e, &mut check, 1, b"GU  ", &mut cb).status, Status::OK);
    assert_eq!(seg_val(&cb[0]), 0);
    e.commit(&mut check, true, None).unwrap();
}

#[test]
fn e_segment_level_independent_sibling_branches_under_hot_root_do_not_block() {
    let e = engine(LockLevel::Segment);
    let mut p1 = sched(&e);
    let mut p2 = sched(&e);

    // P1 holds an uncommitted Exclusive update on BR_A/A001 under R001.
    let mut a1 = vec![vec![0u8; 12], q_root(1), q_a(1)];
    assert_eq!(call(&e, &mut p1, 1, b"GHU ", &mut a1).status, Status::OK);
    assert_eq!(call(&e, &mut p1, 1, b"REPL", &mut [seg_io('A', 1, 101)]).status, Status::OK);

    // While P1 is uncommitted, P2 updates and commits sibling branch BR_B/B001 with 0 waits.
    let before = waits(&e);
    let mut b1 = vec![vec![0u8; 12], q_root(1), q_b(1)];
    assert_eq!(call(&e, &mut p2, 1, b"GHU ", &mut b1).status, Status::OK);
    assert_eq!(call(&e, &mut p2, 1, b"REPL", &mut [seg_io('B', 1, 202)]).status, Status::OK);
    e.commit(&mut p2, true, None).unwrap();
    assert_eq!(waits(&e), before, "sibling branch BR_B/B001 waited while P1 held BR_A/A001");

    e.commit(&mut p1, true, None).unwrap();
}
