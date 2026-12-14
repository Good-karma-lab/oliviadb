// SPDX-License-Identifier: Apache-2.0
//! The log queues commits in memory and the thread that syncs writes them (`wal::buffered`).
//! What must hold is the contract of the log, not the mechanism: a commit acknowledged after
//! a sync that covers it survives a power loss, and what a power loss leaves is a prefix of
//! the commits in their order (no commit survives that follows one that was lost). The
//! expected values are the commits themselves.

use oliviadb_core::clock::ManualClock;
use oliviadb_core::gcommit::Group;
use oliviadb_core::sim::{Faults, SimVfs};
use oliviadb_core::{Db, Options};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

fn open(vfs: &Arc<SimVfs>, sync: bool) -> Db {
    let o = Options { sync, ..Options::tiny() };
    Db::open(vfs.clone(), "db", o, Arc::new(ManualClock::new(1000))).unwrap()
}

fn put(k: &str) -> (Vec<u8>, Option<Vec<u8>>) {
    (k.as_bytes().to_vec(), Some(b"v".to_vec()))
}

fn present(db: &Db, k: &str) -> bool {
    db.get(k.as_bytes(), u64::MAX).unwrap().is_some()
}

#[test]
fn a_commit_of_a_tree_that_syncs_survives_a_power_loss() {
    let vfs = SimVfs::with_faults(7, Faults { torn_tail: true, ..Faults::NONE });
    let mut db = open(&vfs, true);
    for i in 0..20 {
        db.commit(&[put(&format!("k{i:02}"))]).unwrap();
    }
    drop(db);
    vfs.crash();
    let db = open(&vfs, true);
    for i in 0..20 {
        assert!(present(&db, &format!("k{i:02}")), "k{i:02} was acknowledged");
    }
}

#[test]
fn what_a_power_loss_leaves_of_unsynced_commits_is_a_prefix_after_the_last_sync() {
    for seed in 0..40 {
        let vfs = SimVfs::with_faults(seed, Faults { torn_tail: true, ..Faults::NONE });
        let mut db = open(&vfs, false);
        for i in 0..10 {
            db.commit_unsynced(&[put(&format!("k{i:02}"))]).unwrap();
        }
        let (sync, _) = db.log_syncer().expect("a sync handle");
        sync().unwrap();
        for i in 10..30 {
            db.commit_unsynced(&[put(&format!("k{i:02}"))]).unwrap();
        }
        drop(db);
        vfs.crash();
        let db = open(&vfs, false);
        for i in 0..10 {
            assert!(present(&db, &format!("k{i:02}")), "seed {seed}: k{i:02} was covered by a sync");
        }
        let kept = (10..30).take_while(|i| present(&db, &format!("k{i:02}"))).count();
        for i in 10 + kept..30 {
            assert!(!present(&db, &format!("k{i:02}")), "seed {seed}: k{i:02} survived a lost commit before it");
        }
    }
}

/// kill -9 while writers commit concurrently: the power goes off at a random moment; every
/// write whose group-commit wait returned Ok is in the reopened store.
#[test]
fn every_acknowledged_write_survives_a_power_loss_during_concurrent_writes() {
    for seed in 0..12u64 {
        let vfs = SimVfs::with_faults(seed, Faults { torn_tail: true, ..Faults::NONE });
        let db = Arc::new(Mutex::new(open(&vfs, false)));
        let group = Arc::new(Group::default());
        let acked: Arc<Mutex<Vec<String>>> = Arc::default();
        let stop = Arc::new(AtomicBool::new(false));
        let hs: Vec<_> = (0..8)
            .map(|t| {
                let (db, group, acked, stop) = (db.clone(), group.clone(), acked.clone(), stop.clone());
                std::thread::spawn(move || {
                    let mut n = 0;
                    while !stop.load(Ordering::SeqCst) {
                        let key = format!("t{t}-{n:05}");
                        n += 1;
                        let upto = match db.lock().unwrap().commit_unsynced(&[put(&key)]) {
                            Ok(v) => v,
                            Err(_) => return,
                        };
                        let r = group.wait(upto, || {
                            let h = db.lock().unwrap().log_syncer();
                            match h {
                                Some((s, v)) => s().map(|_| v),
                                None => db.lock().unwrap().sync_log(),
                            }
                        });
                        if r.is_ok() {
                            acked.lock().unwrap().push(key);
                        }
                    }
                })
            })
            .collect();
        // Wait for some acknowledgements, then cut the power while the writers go on.
        while acked.lock().unwrap().len() < 20 + (seed as usize * 7) {
            std::thread::yield_now();
        }
        vfs.power_off_after(Some(0));
        stop.store(true, Ordering::SeqCst);
        for h in hs {
            h.join().unwrap();
        }
        drop(db);
        vfs.crash();
        let db = open(&vfs, false);
        let acked = acked.lock().unwrap();
        assert!(acked.len() >= 20);
        for k in acked.iter() {
            assert!(present(&db, k), "seed {seed}: {k} was acknowledged and is lost");
        }
    }
}
