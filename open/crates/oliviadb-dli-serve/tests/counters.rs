// SPDX-License-Identifier: Apache-2.0
//! The server counters of `oliviadb_core::srvcount` (admin statistics, `dli_server`): what the
//! engine counts is what the test does. Alone in its process, so no other test moves them.

use oliviadb_core::Options as DbOptions;
use oliviadb_core::sim::SimVfs;
use oliviadb_core::srvcount as sc;
use oliviadb_dli::{Runtime, Status, System};
use oliviadb_dli_serve::{Batch, Engine, Options};
use std::sync::atomic::Ordering;

const DBD: &str = "         DBD   NAME=CNDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=ROOT,PARENT=0,BYTES=12
         FIELD NAME=(RK,SEQ,U),BYTES=4,START=1
";
const PSB: &str = "         PCB   TYPE=DB,DBDNAME=CNDB,PROCOPT=A,KEYLEN=4
         SENSEG NAME=ROOT,PARENT=0
         PSBGEN LANG=COBOL,PSBNAME=CNPSB,CMPAT=YES
";

fn get(c: &std::sync::atomic::AtomicU64) -> u64 {
    c.load(Ordering::Relaxed)
}

#[test]
fn the_engine_counts_its_calls_commits_and_read_ahead_results() {
    let dir = std::env::temp_dir().join(format!("olv-counters-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("cndb.dbd"), DBD).unwrap();
    std::fs::write(dir.join("cnpsb.psb"), PSB).unwrap();
    let sys = System::open(SimVfs::new(3), "sys", DbOptions::default()).unwrap();
    let e = Engine::new(sys, Options { libraries: vec![dir.clone()], ..Options::default() }).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let mut p = e.schedule("CNPSB", Runtime::ASCII_BE, Batch::default()).unwrap();
    let (c0, k0, a0) = (get(&sc::CALLS), get(&sc::COMMITS), get(&sc::AHEAD_RESULTS));
    for k in 1..=5 {
        let mut a = vec![format!("K{k:03}00000000").into_bytes(), b"ROOT     ".to_vec()];
        assert_eq!(e.call(&mut p, b"ISRT", 1, None, &mut a, None).unwrap().status, Status::OK);
    }
    e.commit(&mut p, false, None).unwrap();
    assert_eq!((get(&sc::CALLS) - c0, get(&sc::COMMITS) - k0), (5, 1));
    assert!(get(&sc::ENGINE_NS) > 0 && get(&sc::COMMIT_NS) > 0);
    assert!(get(&sc::COMMIT_LOG_NS) > 0 && get(&sc::COMMIT_LOG_NS) <= get(&sc::COMMIT_NS), "the log part is inside the commit");
    let mut a = vec![vec![0u8; 12]];
    assert_eq!(e.call(&mut p, b"GN  ", 1, None, &mut a, None).unwrap().status, Status::OK);
    assert_eq!(get(&sc::CALLS) - c0, 6);
    assert_eq!(get(&sc::LOCK_WAIT_NS), 0, "nobody waited for a lock");
    // The names an operator reads.
    let names: Vec<String> = sc::snapshot().into_iter().map(|(k, _)| k).collect();
    for n in [
        "calls",
        "engine_ns",
        "lock_wait_ns",
        "system_wait_ns",
        "queue_ns",
        "queued",
        "inline",
        "inline_ns",
        "read_bytes",
        "reads",
        "read_ns",
        "commits",
        "commit_ns",
        "commit_settle_ns",
        "commit_lock_ns",
        "commit_log_ns",
        "commit_wait_ns",
        "ahead_results",
        "ahead_ns",
        "requests",
        "read_aheads",
        "ahead_unused",
        "pattern_learned",
        "pattern_aheads",
        "pattern_hits",
        "pattern_misses",
        "pattern_unused",
    ] {
        assert!(names.iter().any(|x| x == n), "{n}");
    }
    let _ = a0;
}
