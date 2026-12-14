// SPDX-License-Identifier: Apache-2.0
//! A compaction of level 0 into level 1 rewrites the level-1 tables that hold keys of its
//! inputs, not every table in the inputs' key range. Expected values are the data written
//! (every key reads back its newest value), the tree's own check (tables of a level in key
//! order, no overlap) and the bytes a compaction rewrote against the size of the cold data.

use oliviadb_core::clock::ManualClock;
use oliviadb_core::sim::{Faults, SimVfs};
use oliviadb_core::{Db, Options};
use std::sync::Arc;

fn val(tag: u8, i: usize) -> Vec<u8> {
    let mut v = vec![tag; 100];
    v.extend_from_slice(&i.to_be_bytes());
    v
}

#[test]
fn level_zero_does_not_rewrite_level_one_tables_it_has_no_key_in() {
    let vfs = SimVfs::with_faults(1, Faults::NONE);
    let o = Options { sync: false, ..Options::tiny() };
    let mut db = Db::open(vfs, "db", o, Arc::new(ManualClock::new(1000))).unwrap();
    // Cold data in the middle of the key space, pushed down to level 1.
    for chunk in 0..6 {
        let ops: Vec<_> = (0..60).map(|i| (format!("m{:04}", chunk * 60 + i).into_bytes(), Some(val(b'c', chunk * 60 + i)))).collect();
        db.commit(&ops).unwrap();
        db.flush().unwrap();
    }
    let cold_tables = db.level_counts().iter().skip(1).sum::<usize>();
    assert!(cold_tables >= 3, "the cold data is several tables: {:?}", db.level_counts());
    let cold_bytes = db.stats.bytes_compacted;
    // Hot keys at both ends of the key space, overwritten many times: level 0 spans a..z.
    let before = db.stats.compactions;
    let mut last = 0;
    for round in 0..9 {
        let ops: Vec<_> =
            (0..4).flat_map(|k| [(format!("a{k}").into_bytes(), Some(val(b'h', round))), (format!("z{k}").into_bytes(), Some(val(b'h', round)))]).collect();
        db.commit(&ops).unwrap();
        db.flush().unwrap();
        last = round;
    }
    assert!(db.stats.compactions > before, "level 0 was compacted");
    let rewritten = db.stats.bytes_compacted - cold_bytes;
    let cold_data = 360 * 108;
    eprintln!("rewritten {rewritten}, cold data {cold_data}, levels {:?}", db.level_counts());
    assert!(rewritten < cold_data / 2, "rewrote {rewritten} bytes of level 1 for a few hot keys; the cold data is {cold_data}");
    for k in 0..4 {
        for p in ["a", "z"] {
            assert_eq!(db.get(format!("{p}{k}").as_bytes(), u64::MAX).unwrap(), Some(val(b'h', last)));
        }
    }
    for i in 0..360 {
        assert_eq!(db.get(format!("m{i:04}").as_bytes(), u64::MAX).unwrap(), Some(val(b'c', i)), "cold key {i}");
    }
    let c = db.check();
    assert!(c.problems.is_empty(), "{:?}", c.problems);
    // A level-0 key inside the cold range still reaches its table: the tables it meets are merged.
    db.commit(&[(b"m0100".to_vec(), Some(b"new".to_vec()))]).unwrap();
    for _ in 0..3 {
        db.flush().unwrap();
        db.commit(&[(b"m0100".to_vec(), Some(b"new".to_vec())), (b"a0".to_vec(), Some(b"x".to_vec()))]).unwrap();
    }
    db.flush().unwrap();
    assert_eq!(db.get(b"m0100", u64::MAX).unwrap(), Some(b"new".to_vec()));
    assert_eq!(db.get(b"m0101", u64::MAX).unwrap(), Some(val(b'c', 101)));
    assert!(db.check().problems.is_empty());
}
