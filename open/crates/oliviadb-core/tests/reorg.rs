// SPDX-License-Identifier: Apache-2.0
use oliviadb_core::clock::ManualClock;
use oliviadb_core::vfs::OsVfs;
use oliviadb_core::{Db, Options};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
#[ignore = "physical I/O measurement; run explicitly in release mode"]
fn reorg_throughput() {
    let dir = std::env::temp_dir().join(format!(
        "oliviadb-reorg-bench-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    ));
    struct Clean(std::path::PathBuf);
    impl Drop for Clean {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    std::fs::create_dir(&dir).unwrap();
    let _clean = Clean(dir.clone());
    let opts = Options { memtable_bytes: 64 << 20, l0_compaction_trigger: 100, ..Options::default() };
    let mut db = Db::open(OsVfs::arc(), dir.to_str().unwrap(), opts, Arc::new(ManualClock::new(1000))).unwrap();
    let mut cut = 0;
    for generation in 0..4 {
        for batch in 0..128 {
            let ops: Vec<_> = (0..256u32).map(|i| ((batch * 256 + i).to_be_bytes().to_vec(), Some(vec![generation; 1024]))).collect();
            cut = db.commit(&ops).unwrap();
        }
        db.flush().unwrap();
    }
    db.set_gc_watermark(cut).unwrap();
    let done = db.request_reorg().unwrap();
    let start = Instant::now();
    loop {
        db.maintain().unwrap();
        if let Ok(result) = done.try_recv() {
            let r = result.unwrap();
            let secs = start.elapsed().as_secs_f64();
            let mb = r.before_bytes as f64 / 1e6;
            eprintln!(
                "reorg {} -> {} bytes in {secs:.3} s: {:.1} MB/s, {:.2} s/GB of installed input",
                r.before_bytes,
                r.after_bytes,
                mb / secs,
                1000. * secs / mb
            );
            assert!(r.after_bytes * 3 < r.before_bytes);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "reorg did not finish");
        std::thread::sleep(Duration::from_millis(1));
    }
    for i in 0..32768u32 {
        assert_eq!(db.get(&i.to_be_bytes(), u64::MAX).unwrap().unwrap(), [3; 1024]);
    }
}
