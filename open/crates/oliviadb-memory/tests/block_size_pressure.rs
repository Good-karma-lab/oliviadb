// SPDX-License-Identifier: Apache-2.0
//! Host benchmark under memory pressure (working set >> configured block cache): compares
//! 4 KiB vs 16 KiB SST blocks for point reads and range scans across raw `Db`, `StateStore`
//! (`get`, `list`), and `Memory` (`entity_facts`, `episodes`, `recall`).
//!
//! Run in release mode (ignored by default because building ~200 MB stores takes tens of
//! seconds):
//! ```text
//! cargo test --release -p oliviadb-memory --test block_size_pressure -- --ignored --nocapture
//! ```
//! Environment overrides: `PRESSURE_DATA_MB` (default 200), `PRESSURE_CACHE_MB` (default 16),
//! `PRESSURE_ROUNDS` (default 3).

use oliviadb_core::clock::SystemClock;
use oliviadb_core::error::Result as CoreResult;
use oliviadb_core::node::Node;
use oliviadb_core::otx::TxPolicy;
use oliviadb_core::vfs::{OsVfs, StoreLock, VFile, Vfs};
use oliviadb_core::{Db, Options};
use oliviadb_memory::crypto::KeyStore;
use oliviadb_memory::state::{Put, StateStore};
use oliviadb_memory::text::HashEmbedder;
use oliviadb_memory::*;
use serde_json::json;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Default)]
struct Counts {
    reads: AtomicU64,
    bytes: AtomicU64,
    touched: Mutex<HashSet<(u64, u64)>>,
    pages: AtomicU64,
}

impl Counts {
    fn reset(&self) {
        self.reads.store(0, Ordering::Relaxed);
        self.bytes.store(0, Ordering::Relaxed);
        self.pages.store(0, Ordering::Relaxed);
        self.touched.lock().unwrap().clear();
    }

    fn end_op(&self) {
        let mut t = self.touched.lock().unwrap();
        self.pages.fetch_add(t.len() as u64, Ordering::Relaxed);
        t.clear();
    }

    fn snapshot(&self) -> (u64, u64, u64) {
        (self.reads.load(Ordering::Relaxed), self.bytes.load(Ordering::Relaxed), self.pages.load(Ordering::Relaxed))
    }
}

struct CountFile(Box<dyn VFile>, Arc<Counts>, u64);

impl VFile for CountFile {
    fn len(&self) -> CoreResult<u64> {
        self.0.len()
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> CoreResult<()> {
        self.1.reads.fetch_add(1, Ordering::Relaxed);
        self.1.bytes.fetch_add(buf.len() as u64, Ordering::Relaxed);
        if !buf.is_empty() {
            let mut t = self.1.touched.lock().unwrap();
            for pg in off / 4096..=(off + buf.len() as u64 - 1) / 4096 {
                t.insert((self.2, pg));
            }
        }
        self.0.read_at(off, buf)
    }
    fn append(&mut self, d: &[u8]) -> CoreResult<()> {
        self.0.append(d)
    }
    fn sync(&mut self) -> CoreResult<()> {
        self.0.sync()
    }
    fn syncer(&self) -> Option<oliviadb_core::vfs::Syncer> {
        self.0.syncer()
    }
    fn preallocate(&mut self, b: u64) {
        self.0.preallocate(b)
    }
    fn seal(&mut self) {
        self.0.seal()
    }
    fn truncate(&mut self, l: u64) -> CoreResult<()> {
        self.0.truncate(l)
    }
}

fn path_id(p: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

struct CountVfs(Arc<Counts>);

impl Vfs for CountVfs {
    fn create(&self, p: &str) -> CoreResult<Box<dyn VFile>> {
        Ok(Box::new(CountFile(OsVfs.create(p)?, self.0.clone(), path_id(p))))
    }
    fn open(&self, p: &str) -> CoreResult<Box<dyn VFile>> {
        Ok(Box::new(CountFile(OsVfs.open(p)?, self.0.clone(), path_id(p))))
    }
    fn exists(&self, p: &str) -> bool {
        OsVfs.exists(p)
    }
    fn remove(&self, p: &str) -> CoreResult<()> {
        OsVfs.remove(p)
    }
    fn rename(&self, a: &str, b: &str) -> CoreResult<()> {
        OsVfs.rename(a, b)
    }
    fn list(&self, d: &str) -> CoreResult<Vec<String>> {
        OsVfs.list(d)
    }
    fn mkdir_all(&self, d: &str) -> CoreResult<()> {
        OsVfs.mkdir_all(d)
    }
    fn sync_dir(&self, d: &str) -> CoreResult<()> {
        OsVfs.sync_dir(d)
    }
    fn lock_store(&self, d: &str) -> CoreResult<StoreLock> {
        OsVfs.lock_store(d)
    }
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn xorshift(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("oliviadb-blk-pressure-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Copy every latest entry from `src` in sorted order into a fresh single-level `Db` built
/// with `block_size` blocks (identical keys, values and timestamps, zero L0 overlap).
fn clone_with_block_size(src: &Db, dst_dir: &Path, block_size: usize) -> u64 {
    let _ = std::fs::remove_dir_all(dst_dir);
    let opts = Options { block_size, sync: false, background: false, cache_bytes: 8 << 20, ..Options::default() };
    let mut dst = Db::open(OsVfs::arc(), dst_dir.to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
    let mut bl = dst.bulk_load_disjoint().unwrap();
    let mut it = src.iter(u64::MAX);
    it.seek(b"").unwrap();
    let mut max_ts = 1u64;
    while it.valid() {
        let ts = it.version().max(1);
        max_ts = max_ts.max(ts);
        bl.add(it.key(), ts, Some(it.value())).unwrap();
        it.next().unwrap();
    }
    drop(it);
    let last_ts = src.last_ts().max(max_ts);
    dst.finish_bulk_load(bl, last_ts, 0).unwrap();
    dst.table_bytes()
}

#[derive(Clone, Copy)]
struct Sample {
    us_per_op: f64,
    reads_per_op: f64,
    bytes_per_op: f64,
    pages_per_op: f64,
    hit_pct: f64,
}

fn median_sample(mut xs: Vec<Sample>) -> Sample {
    xs.sort_by(|a, b| a.us_per_op.total_cmp(&b.us_per_op));
    xs[xs.len() / 2]
}

fn print_comparison(label: &str, s4: Sample, s16: Sample) {
    let ratio_us = s4.us_per_op / s16.us_per_op;
    let ratio_bytes = s4.bytes_per_op / s16.bytes_per_op.max(1.0);
    println!(
        "{label:<28} | 4K: {:7.1} us/op, {:6.2} rd, {:7.0} B, {:5.2} pg, {:5.1}% hit | 16K: {:7.1} us/op, {:6.2} rd, {:7.0} B, {:5.2} pg, {:5.1}% hit | 4K/16K: {:.2}x time, {:.2}x B",
        s4.us_per_op,
        s4.reads_per_op,
        s4.bytes_per_op,
        s4.pages_per_op,
        s4.hit_pct,
        s16.us_per_op,
        s16.reads_per_op,
        s16.bytes_per_op,
        s16.pages_per_op,
        s16.hit_pct,
        ratio_us,
        ratio_bytes
    );
}

#[test]
#[ignore]
fn raw_db_pressure_4k_vs_16k() {
    let data_mb = env_usize("PRESSURE_DATA_MB", 200);
    let cache_mb = env_usize("PRESSURE_CACHE_MB", 16);
    let rounds = env_usize("PRESSURE_ROUNDS", 3);
    let root = temp_dir("rawdb");

    // ~512 B values so ~4 KiB holds ~7 entries and ~16 KiB holds ~28 entries.
    let val_len = 512usize;
    let count = (data_mb * 1024 * 1024) / (val_len + 24);
    let mut payload = vec![0u8; val_len];
    for (i, b) in payload.iter_mut().enumerate() {
        *b = b'a' + (i % 26) as u8;
    }

    let build = |dir: &Path, block_size: usize| -> u64 {
        let opts = Options { block_size, sync: false, background: false, cache_bytes: 8 << 20, ..Options::default() };
        let mut db = Db::open(OsVfs::arc(), dir.to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
        let mut bl = db.bulk_load_disjoint().unwrap();
        for i in 0..count {
            let k = format!("k/{i:08}");
            let mut v = payload.clone();
            v[..8].copy_from_slice(&(i as u64).to_be_bytes());
            bl.add(k.as_bytes(), 1, Some(&v)).unwrap();
        }
        db.finish_bulk_load(bl, 1, 0).unwrap();
        db.table_bytes()
    };

    let d4 = root.join("db4k");
    let d16 = root.join("db16k");
    let b4 = build(&d4, 4 << 10);
    let b16 = build(&d16, 16 << 10);
    println!(
        "\n=== raw Db (entries={count}, cache={cache_mb} MiB, SST 4K={:.1} MiB, SST 16K={:.1} MiB, rounds={rounds}) ===",
        b4 as f64 / (1024.0 * 1024.0),
        b16 as f64 / (1024.0 * 1024.0)
    );

    let open_counted = |dir: &Path, block_size: usize| -> (Db, Arc<Counts>) {
        let c = Arc::new(Counts::default());
        let vfs: Arc<dyn Vfs> = Arc::new(CountVfs(c.clone()));
        let opts = Options { block_size, sync: false, background: false, cache_bytes: cache_mb << 20, ..Options::default() };
        let db = Db::open(vfs, dir.to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
        (db, c)
    };

    let mut pt_all_4 = vec![];
    let mut pt_all_16 = vec![];
    let mut pt_hot_4 = vec![];
    let mut pt_hot_16 = vec![];
    let mut sc200_4 = vec![];
    let mut sc200_16 = vec![];
    let mut sc1000_4 = vec![];
    let mut sc1000_16 = vec![];
    let mut scfull_4 = vec![];
    let mut scfull_16 = vec![];

    // Scattered hot set: 3,000 keys spread uniformly across the full 200 MB dataset.
    // Under 4 KiB blocks, ~3,000 blocks (~12 MiB) fit in a 16 MiB cache; under 16 KiB blocks,
    // ~3,000 blocks (~48 MiB) overflow the 16 MiB cache and thrash.
    let hot_keys = ((cache_mb * 3 / 4) * 256).clamp(500, count / 4);
    let hot_stride = (count / hot_keys).max(1);

    for r in 0..rounds {
        for &(bs, dir, is4) in &[(4 << 10, &d4, true), (16 << 10, &d16, false)] {
            // 1. Uniform point reads over the full ~200 MB dataset.
            let (db, c) = open_counted(dir, bs);
            let n_pt = 10_000usize;
            let mut rng = 0x9e37_79b9_7f4a_7c15u64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = db.cache_stats();
            let t0 = Instant::now();
            for _ in 0..n_pt {
                let ix = (xorshift(&mut rng) as usize) % count;
                let k = format!("k/{ix:08}");
                assert!(db.get(k.as_bytes(), u64::MAX).unwrap().is_some());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = db.cache_stats();
            let (rd, by, pg) = c.snapshot();
            let hits = h1.saturating_sub(h0);
            let misses = m1.saturating_sub(m0);
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_pt as f64,
                reads_per_op: rd as f64 / n_pt as f64,
                bytes_per_op: by as f64 / n_pt as f64,
                pages_per_op: pg as f64 / n_pt as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                pt_all_4.push(s);
            } else {
                pt_all_16.push(s);
            }
            drop(db);

            // 2. Scattered hot-set point reads (~3,000 scattered keys: fits in 16 MiB at 4K, thrashes at 16K).
            let (db, c) = open_counted(dir, bs);
            let mut rng = 0xd1b5_4a32_d192_ed03u64 ^ (r as u64 + 1);
            // Warm pass to load the scattered hot set into the cache.
            for hi in 0..hot_keys {
                let ix = (hi * hot_stride) % count;
                let k = format!("k/{ix:08}");
                let _ = db.get(k.as_bytes(), u64::MAX).unwrap();
            }
            c.reset();
            let (h0, m0) = db.cache_stats();
            let t0 = Instant::now();
            for _ in 0..n_pt {
                let ix = (((xorshift(&mut rng) as usize) % hot_keys) * hot_stride) % count;
                let k = format!("k/{ix:08}");
                assert!(db.get(k.as_bytes(), u64::MAX).unwrap().is_some());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = db.cache_stats();
            let (rd, by, pg) = c.snapshot();
            let hits = h1.saturating_sub(h0);
            let misses = m1.saturating_sub(m0);
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_pt as f64,
                reads_per_op: rd as f64 / n_pt as f64,
                bytes_per_op: by as f64 / n_pt as f64,
                pages_per_op: pg as f64 / n_pt as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                pt_hot_4.push(s);
            } else {
                pt_hot_16.push(s);
            }
            drop(db);

            // 3. Range scans of 200 consecutive keys (cold/pressured).
            let (db, c) = open_counted(dir, bs);
            let n_sc = 500usize;
            let mut rng = 0x517c_c1b7_2722_0a95u64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = db.cache_stats();
            let t0 = Instant::now();
            for _ in 0..n_sc {
                let start = (xorshift(&mut rng) as usize) % count.saturating_sub(200).max(1);
                let k = format!("k/{start:08}");
                let mut it = db.iter(u64::MAX);
                it.seek(k.as_bytes()).unwrap();
                let mut got = 0;
                while it.valid() && got < 200 {
                    got += 1;
                    it.next().unwrap();
                }
                assert_eq!(got, 200);
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = db.cache_stats();
            let (rd, by, pg) = c.snapshot();
            let hits = h1.saturating_sub(h0);
            let misses = m1.saturating_sub(m0);
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_sc as f64,
                reads_per_op: rd as f64 / n_sc as f64,
                bytes_per_op: by as f64 / n_sc as f64,
                pages_per_op: pg as f64 / n_sc as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                sc200_4.push(s);
            } else {
                sc200_16.push(s);
            }
            drop(db);

            // 4. Range scans of 1,000 consecutive keys.
            let (db, c) = open_counted(dir, bs);
            let n_sc1k = 200usize;
            let mut rng = 0xa24b_aed4_963e_e407u64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = db.cache_stats();
            let t0 = Instant::now();
            for _ in 0..n_sc1k {
                let start = (xorshift(&mut rng) as usize) % count.saturating_sub(1000).max(1);
                let k = format!("k/{start:08}");
                let mut it = db.iter(u64::MAX);
                it.seek(k.as_bytes()).unwrap();
                let mut got = 0;
                while it.valid() && got < 1000 {
                    got += 1;
                    it.next().unwrap();
                }
                assert_eq!(got, 1000);
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = db.cache_stats();
            let (rd, by, pg) = c.snapshot();
            let hits = h1.saturating_sub(h0);
            let misses = m1.saturating_sub(m0);
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_sc1k as f64,
                reads_per_op: rd as f64 / n_sc1k as f64,
                bytes_per_op: by as f64 / n_sc1k as f64,
                pages_per_op: pg as f64 / n_sc1k as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                sc1000_4.push(s);
            } else {
                sc1000_16.push(s);
            }
            drop(db);

            // 5. Full sequential scan over the entire ~200 MB dataset.
            let (db, c) = open_counted(dir, bs);
            c.reset();
            let (h0, m0) = db.cache_stats();
            let t0 = Instant::now();
            let mut it = db.iter(u64::MAX);
            it.seek(b"").unwrap();
            let mut got = 0usize;
            while it.valid() {
                got += 1;
                it.next().unwrap();
            }
            c.end_op();
            let dt = t0.elapsed();
            assert_eq!(got, count);
            let (h1, m1) = db.cache_stats();
            let (rd, by, pg) = c.snapshot();
            let hits = h1.saturating_sub(h0);
            let misses = m1.saturating_sub(m0);
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6,
                reads_per_op: rd as f64,
                bytes_per_op: by as f64,
                pages_per_op: pg as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                scfull_4.push(s);
            } else {
                scfull_16.push(s);
            }
            drop(db);
        }
    }

    print_comparison("Db::get (uniform 200M)", median_sample(pt_all_4), median_sample(pt_all_16));
    print_comparison("Db::get (scattered hot)", median_sample(pt_hot_4), median_sample(pt_hot_16));
    print_comparison("Db::iter (scan 200)", median_sample(sc200_4), median_sample(sc200_16));
    print_comparison("Db::iter (scan 1000)", median_sample(sc1000_4), median_sample(sc1000_16));
    print_comparison("Db::iter (full scan)", median_sample(scfull_4), median_sample(scfull_16));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn state_tree_pressure_4k_vs_16k() {
    let data_mb = env_usize("PRESSURE_DATA_MB", 200);
    let cache_mb = env_usize("PRESSURE_CACHE_MB", 16);
    let rounds = env_usize("PRESSURE_ROUNDS", 3);
    let root = temp_dir("state");

    // ~500 B sealed JSON value + version entry => ~600 B on disk per item.
    let n_ns = 40usize;
    let total_items = ((data_mb * 1024 * 1024) / 600).max(n_ns * 200);
    let per_ns = total_items / n_ns;
    let total_items = n_ns * per_ns;

    let key_dir = root.join("keys");
    let master = oliviadb_testkit::key("pressure-state-1");
    let stage_dir = root.join("stage");
    {
        let keys = Arc::new(KeyStore::at(&key_dir, master).unwrap());
        let opts = Options { block_size: 16 << 10, sync: false, background: true, cache_bytes: 32 << 20, memtable_bytes: 16 << 20, ..Options::default() };
        let db = Db::open(OsVfs::arc(), stage_dir.to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
        let st = StateStore::open_with_db(db, keys, Arc::new(HashEmbedder { dims: 64 }), Arc::new(SystemClock), None).unwrap();
        let pad = "x".repeat(420);
        let put = Put { index: Some(vec![]), ..Put::default() };
        for ns_i in 0..n_ns {
            let ns = vec!["bench".to_string(), format!("ns{ns_i:02}")];
            let mut k_i = 0;
            while k_i < per_ns {
                let end = (k_i + 500).min(per_ns);
                st.transact("acme", "agent-a", TxPolicy::default(), |tx| {
                    for j in k_i..end {
                        tx.put(&ns, &format!("k{j:06}"), json!({"id": j, "ns": ns_i, "body": &pad}), &put)?;
                    }
                    Ok(())
                })
                .unwrap();
                k_i = end;
            }
        }
        st.with_tree(|db| {
            db.flush().unwrap();
            db.wait_background().unwrap();
        });
    }

    let d4 = root.join("state4k");
    let d16 = root.join("state16k");
    let (b4, b16) = {
        let src = Db::open(
            OsVfs::arc(),
            stage_dir.to_str().unwrap(),
            Options { sync: false, background: false, cache_bytes: 8 << 20, ..Options::default() },
            Arc::new(SystemClock),
        )
        .unwrap();
        (clone_with_block_size(&src, &d4, 4 << 10), clone_with_block_size(&src, &d16, 16 << 10))
    };
    let _ = std::fs::remove_dir_all(&stage_dir);

    println!(
        "\n=== StateStore (items={total_items} in {n_ns} ns, cache={cache_mb} MiB, SST 4K={:.1} MiB, SST 16K={:.1} MiB, rounds={rounds}) ===",
        b4 as f64 / (1024.0 * 1024.0),
        b16 as f64 / (1024.0 * 1024.0)
    );

    let open_state = |dir: &Path, block_size: usize| -> (StateStore, Arc<Counts>) {
        let c = Arc::new(Counts::default());
        let vfs: Arc<dyn Vfs> = Arc::new(CountVfs(c.clone()));
        let opts = Options { block_size, sync: false, background: false, cache_bytes: cache_mb << 20, ..Options::default() };
        let db = Db::open(vfs, dir.to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
        let keys = Arc::new(KeyStore::at(&key_dir, master).unwrap());
        let st = StateStore::open_with_db(db, keys, Arc::new(HashEmbedder { dims: 64 }), Arc::new(SystemClock), None).unwrap();
        (st, c)
    };

    let mut get_all_4 = vec![];
    let mut get_all_16 = vec![];
    let mut get_hot_4 = vec![];
    let mut get_hot_16 = vec![];
    let mut list100_4 = vec![];
    let mut list100_16 = vec![];
    let mut list1000_4 = vec![];
    let mut list1000_16 = vec![];

    // Scattered hot set: ~2,000 keys (item + version blocks fit in 16 MiB at 4K, thrash at 16K).
    let hot_keys = (cache_mb * 128).clamp(400, total_items / 4);
    let hot_stride = (total_items / hot_keys).max(1);

    for r in 0..rounds {
        for &(bs, dir, is4) in &[(4 << 10, &d4, true), (16 << 10, &d16, false)] {
            // 1. Uniform point reads over full dataset.
            let (st, c) = open_state(dir, bs);
            let n_get = 5_000usize;
            let mut rng = 0x1234_5678_9abc_def0u64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = st.with_tree(|db| db.cache_stats());
            let t0 = Instant::now();
            for _ in 0..n_get {
                let ix = (xorshift(&mut rng) as usize) % total_items;
                let ns = vec!["bench".to_string(), format!("ns{:02}", ix / per_ns)];
                let k = format!("k{:06}", ix % per_ns);
                assert!(st.get("acme", "agent-a", &ns, &k).unwrap().is_some());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = st.with_tree(|db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_get as f64,
                reads_per_op: rd as f64 / n_get as f64,
                bytes_per_op: by as f64 / n_get as f64,
                pages_per_op: pg as f64 / n_get as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                get_all_4.push(s);
            } else {
                get_all_16.push(s);
            }
            drop(st);

            // 2. Scattered hot-set point reads (fits in 16 MiB at 4K, thrashes at 16K).
            let (st, c) = open_state(dir, bs);
            let mut rng = 0x243f_6a88_85a3_08d3u64 ^ (r as u64 + 1);
            for hi in 0..hot_keys {
                let ix = (hi * hot_stride) % total_items;
                let ns = vec!["bench".to_string(), format!("ns{:02}", ix / per_ns)];
                let k = format!("k{:06}", ix % per_ns);
                let _ = st.get("acme", "agent-a", &ns, &k).unwrap();
            }
            c.reset();
            let (h0, m0) = st.with_tree(|db| db.cache_stats());
            let t0 = Instant::now();
            for _ in 0..n_get {
                let ix = (((xorshift(&mut rng) as usize) % hot_keys) * hot_stride) % total_items;
                let ns = vec!["bench".to_string(), format!("ns{:02}", ix / per_ns)];
                let k = format!("k{:06}", ix % per_ns);
                assert!(st.get("acme", "agent-a", &ns, &k).unwrap().is_some());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = st.with_tree(|db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_get as f64,
                reads_per_op: rd as f64 / n_get as f64,
                bytes_per_op: by as f64 / n_get as f64,
                pages_per_op: pg as f64 / n_get as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                get_hot_4.push(s);
            } else {
                get_hot_16.push(s);
            }
            drop(st);

            // 3. StateStore::list (page of 100).
            let (st, c) = open_state(dir, bs);
            let n_l100 = 300usize;
            let mut rng = 0x1319_8a2e_0370_7344u64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = st.with_tree(|db| db.cache_stats());
            let t0 = Instant::now();
            for _ in 0..n_l100 {
                let ns_i = (xorshift(&mut rng) as usize) % n_ns;
                let off = (xorshift(&mut rng) as usize) % per_ns.saturating_sub(101).max(1);
                let ns = vec!["bench".to_string(), format!("ns{ns_i:02}")];
                let after = format!("k{off:06}");
                let page = st.list("acme", "agent-a", &ns, Some(&after), 100, false).unwrap();
                assert_eq!(page.len(), 100);
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = st.with_tree(|db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_l100 as f64,
                reads_per_op: rd as f64 / n_l100 as f64,
                bytes_per_op: by as f64 / n_l100 as f64,
                pages_per_op: pg as f64 / n_l100 as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                list100_4.push(s);
            } else {
                list100_16.push(s);
            }
            drop(st);

            // 4. StateStore::list (page of 1,000, or smaller when dry-run per_ns < 1002).
            let (st, c) = open_state(dir, bs);
            let n_l1000 = 100usize;
            let page_big = 1000.min(per_ns.saturating_sub(2)).max(1);
            let mut rng = 0xa409_3822_299f_31d0u64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = st.with_tree(|db| db.cache_stats());
            let t0 = Instant::now();
            for _ in 0..n_l1000 {
                let ns_i = (xorshift(&mut rng) as usize) % n_ns;
                let off = (xorshift(&mut rng) as usize) % per_ns.saturating_sub(page_big + 1).max(1);
                let ns = vec!["bench".to_string(), format!("ns{ns_i:02}")];
                let after = format!("k{off:06}");
                let page = st.list("acme", "agent-a", &ns, Some(&after), page_big, false).unwrap();
                assert_eq!(page.len(), page_big);
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = st.with_tree(|db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_l1000 as f64,
                reads_per_op: rd as f64 / n_l1000 as f64,
                bytes_per_op: by as f64 / n_l1000 as f64,
                pages_per_op: pg as f64 / n_l1000 as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                list1000_4.push(s);
            } else {
                list1000_16.push(s);
            }
            drop(st);
        }
    }

    print_comparison("state::get (uniform 200M)", median_sample(get_all_4), median_sample(get_all_16));
    print_comparison("state::get (scattered hot)", median_sample(get_hot_4), median_sample(get_hot_16));
    print_comparison("state::list (limit 100)", median_sample(list100_4), median_sample(list100_16));
    print_comparison("state::list (limit 1000)", median_sample(list1000_4), median_sample(list1000_16));
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
#[ignore]
fn memory_tree_pressure_4k_vs_16k() {
    let data_mb = env_usize("PRESSURE_MEM_DATA_MB", env_usize("PRESSURE_DATA_MB", 200));
    let cache_mb = env_usize("PRESSURE_CACHE_MB", 16);
    let rounds = env_usize("PRESSURE_ROUNDS", 3);
    let root = temp_dir("memory");

    let master = oliviadb_testkit::key("pressure-mem-1");
    let stage = root.join("stage");
    let topics = [
        "settlement",
        "liquidity",
        "margin",
        "collateral",
        "treasury",
        "custody",
        "clearing",
        "ledger",
        "reconcile",
        "overdraft",
        "remittance",
        "invoice",
        "payroll",
        "escrow",
        "fxswap",
        "hedging",
    ];
    let cities = ["Zurich", "London", "Frankfurt", "Tokyo", "Singapore", "Toronto", "Dublin", "Madrid"];
    let target_bytes = (data_mb as u64) * 1024 * 1024;
    let n_entities = 500usize;
    let n_threads = 200usize;
    let mut n_remember = 0usize;
    {
        let mut cfg = Config::new(&stage, master);
        cfg.embedder = Arc::new(HashEmbedder { dims: 256 });
        cfg.cache_bytes = Some(32 << 20);
        cfg.index_budget_bytes = 64 << 20;
        cfg.allow_format_upgrade = true;
        let opts = Options { block_size: 16 << 10, sync: false, background: true, cache_bytes: 32 << 20, memtable_bytes: 16 << 20, ..Options::default() };
        std::fs::create_dir_all(&stage).unwrap();
        let dur = Db::open(OsVfs::arc(), stage.join("durable").to_str().unwrap(), opts.clone(), Arc::new(SystemClock)).unwrap();
        let ses = Db::open(OsVfs::arc(), stage.join("session").to_str().unwrap(), opts.clone(), Arc::new(SystemClock)).unwrap();
        let st = Db::open(OsVfs::arc(), stage.join("state").to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
        let m = Memory::open_with_state(cfg, dur, ses, Some(st)).unwrap();
        let filler = "quarterly operational review notes detailing transaction routing latency and risk limits ";
        loop {
            let i = n_remember;
            let e_ix = i % n_entities;
            let ent = format!("Client{e_ix:04}");
            let topic = topics[i % topics.len()];
            let city = cities[(i / topics.len()) % cities.len()];
            let thread = format!("th{:04}", i % n_threads);
            let attr = format!("hub{}", (i / n_entities) % 8);
            let val = format!("{city} {topic} ref{i:06}");
            // ~1.4 KiB text + 256-dim vector + BM25 postings + claim => ~4-6 KiB on disk per remember.
            let text = format!(
                "{ent} handles {val} operations. {} {} {} {} {} {} {} {} {} {} {} {}",
                filler, filler, filler, filler, filler, filler, filler, filler, filler, filler, filler, filler
            );
            m.remember(&Remember {
                tenant: "acme".into(),
                principal: "agent-a".into(),
                thread,
                step_id: format!("st-{i:06}"),
                text,
                at_ms: Some(1_700_000_000_000 + (i as u64) * 1000),
                entities: vec![ent.clone()],
                claims: vec![ClaimIn { entity: ent, attr, value: val, valid_from: None, inferred: false }],
                durability: Durability::Durable,
                visibility: Visibility::Tenant,
            })
            .unwrap();
            n_remember += 1;
            if n_remember.is_multiple_of(1000) {
                let sz = m.with_tree(true, |db| {
                    let _ = db.flush();
                    let _ = db.wait_background();
                    db.table_bytes()
                });
                if sz >= target_bytes {
                    break;
                }
            }
        }
        m.with_tree(true, |db| {
            db.flush().unwrap();
            db.wait_background().unwrap();
        });
        m.with_tree(false, |db| {
            db.flush().unwrap();
            db.wait_background().unwrap();
        });
    }

    // Clone the staged durable/session/state trees into identical 4K and 16K stores.
    let copy_keys = |dst: &Path| {
        let src_k = stage.join("keys");
        let dst_k = dst.join("keys");
        std::fs::create_dir_all(&dst_k).unwrap();
        for e in std::fs::read_dir(&src_k).unwrap() {
            let e = e.unwrap();
            std::fs::copy(e.path(), dst_k.join(e.file_name())).unwrap();
        }
        // Copy format mark if present.
        let fm = stage.join("FORMAT");
        if fm.exists() {
            let _ = std::fs::copy(&fm, dst.join("FORMAT"));
        }
    };

    let m4 = root.join("mem4k");
    let m16 = root.join("mem16k");
    std::fs::create_dir_all(&m4).unwrap();
    std::fs::create_dir_all(&m16).unwrap();
    copy_keys(&m4);
    copy_keys(&m16);

    let (b4, b16) = {
        let ro = Options { sync: false, background: false, cache_bytes: 8 << 20, ..Options::default() };
        let sd = Db::open(OsVfs::arc(), stage.join("durable").to_str().unwrap(), ro.clone(), Arc::new(SystemClock)).unwrap();
        let ss = Db::open(OsVfs::arc(), stage.join("session").to_str().unwrap(), ro.clone(), Arc::new(SystemClock)).unwrap();
        let st = Db::open(OsVfs::arc(), stage.join("state").to_str().unwrap(), ro, Arc::new(SystemClock)).unwrap();
        let b4 = clone_with_block_size(&sd, &m4.join("durable"), 4 << 10);
        clone_with_block_size(&ss, &m4.join("session"), 4 << 10);
        clone_with_block_size(&st, &m4.join("state"), 4 << 10);
        let b16 = clone_with_block_size(&sd, &m16.join("durable"), 16 << 10);
        clone_with_block_size(&ss, &m16.join("session"), 16 << 10);
        clone_with_block_size(&st, &m16.join("state"), 16 << 10);
        (b4, b16)
    };
    let _ = std::fs::remove_dir_all(&stage);

    println!(
        "\n=== Memory (remembers={n_remember}, threads={n_threads}, cache={cache_mb} MiB, index_budget={cache_mb} MiB, durable SST 4K={:.1} MiB, 16K={:.1} MiB, rounds={rounds}) ===",
        b4 as f64 / (1024.0 * 1024.0),
        b16 as f64 / (1024.0 * 1024.0)
    );

    let open_mem = |dir: &Path, block_size: usize| -> (Memory, Arc<Counts>) {
        let c = Arc::new(Counts::default());
        let vfs: Arc<dyn Vfs> = Arc::new(CountVfs(c.clone()));
        let node = Node::new(cache_mb << 20, 1024, usize::MAX);
        let opts = Options { block_size, sync: false, background: false, node: Some(node), ..Options::default() };
        let dur = Db::open(vfs.clone(), dir.join("durable").to_str().unwrap(), opts.clone(), Arc::new(SystemClock)).unwrap();
        let ses = Db::open(vfs.clone(), dir.join("session").to_str().unwrap(), opts.clone(), Arc::new(SystemClock)).unwrap();
        let st = Db::open(vfs, dir.join("state").to_str().unwrap(), opts, Arc::new(SystemClock)).unwrap();
        let mut cfg = Config::new(dir, master);
        cfg.embedder = Arc::new(HashEmbedder { dims: 256 });
        cfg.cache_bytes = Some(cache_mb << 20);
        cfg.index_budget_bytes = cache_mb << 20;
        cfg.allow_format_upgrade = true;
        let m = Memory::open_with_state(cfg, dur, ses, Some(st)).unwrap();
        (m, c)
    };

    let viewer = Viewer { tenant: "acme".into(), principal: "agent-a".into(), teams: vec![] };
    let mut facts_4 = vec![];
    let mut facts_16 = vec![];
    let mut eps_4 = vec![];
    let mut eps_16 = vec![];
    let mut rec_4 = vec![];
    let mut rec_16 = vec![];

    for r in 0..rounds {
        for &(bs, dir, is4) in &[(4 << 10, &m4, true), (16 << 10, &m16, false)] {
            // 1. Memory::entity_facts (point/prefix reads across full dataset).
            let (m, c) = open_mem(dir, bs);
            let n_f = 2_000usize;
            let mut rng = 0x3c6e_f372_fe94_f82bu64 ^ (r as u64 + 1);
            let live_ents = n_remember.min(n_entities);
            c.reset();
            let (h0, m0) = m.with_tree(true, |db| db.cache_stats());
            let t0 = Instant::now();
            for _ in 0..n_f {
                let ix = (xorshift(&mut rng) as usize) % live_ents;
                let ent = format!("Client{ix:04}");
                let f = m.entity_facts(&viewer, &ent, None, false).unwrap();
                assert!(!f.is_empty());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = m.with_tree(true, |db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_f as f64,
                reads_per_op: rd as f64 / n_f as f64,
                bytes_per_op: by as f64 / n_f as f64,
                pages_per_op: pg as f64 / n_f as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                facts_4.push(s);
            } else {
                facts_16.push(s);
            }
            drop(m);

            // 2. Memory::episodes (thread scans across full dataset).
            let (m, c) = open_mem(dir, bs);
            let n_e = n_threads.min(40);
            c.reset();
            let (h0, m0) = m.with_tree(true, |db| db.cache_stats());
            let t0 = Instant::now();
            for ti in 0..n_e {
                let th = format!("th{ti:04}");
                let eps = m.episodes(&viewer, "agent-a", Some(&th));
                assert!(!eps.is_empty());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = m.with_tree(true, |db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_e as f64,
                reads_per_op: rd as f64 / n_e as f64,
                bytes_per_op: by as f64 / n_e as f64,
                pages_per_op: pg as f64 / n_e as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                eps_4.push(s);
            } else {
                eps_16.push(s);
            }
            drop(m);

            // 3. Memory::recall (hybrid search + doc fetches under memory pressure).
            let (m, c) = open_mem(dir, bs);
            let n_r = 8usize;
            let mut rng = 0xbb67_ae85_84ca_a73bu64 ^ (r as u64 + 1);
            c.reset();
            let (h0, m0) = m.with_tree(true, |db| db.cache_stats());
            let t0 = Instant::now();
            for _ in 0..n_r {
                let ix = (xorshift(&mut rng) as usize) % n_remember;
                let topic = topics[ix % topics.len()];
                let city = cities[(ix / topics.len()) % cities.len()];
                let th = format!("th{:04}", ix % n_threads);
                let e_ix = ix % n_entities;
                let q = Recall {
                    tenant: "acme".into(),
                    principal: "agent-a".into(),
                    teams: vec![],
                    query: format!("Client{e_ix:04} {topic} {city} ref{ix:06}"),
                    thread: Some(th),
                    budget: 1500,
                    valid_at: None,
                    known_at: None,
                    min_ts: None,
                    already: vec![],
                    alternatives: false,
                };
                let pack = m.recall(&q).unwrap();
                assert!(!pack.items.is_empty());
                c.end_op();
            }
            let dt = t0.elapsed();
            let (h1, m1) = m.with_tree(true, |db| db.cache_stats());
            let (rd, by, pg) = c.snapshot();
            let (hits, misses) = (h1.saturating_sub(h0), m1.saturating_sub(m0));
            let s = Sample {
                us_per_op: dt.as_secs_f64() * 1e6 / n_r as f64,
                reads_per_op: rd as f64 / n_r as f64,
                bytes_per_op: by as f64 / n_r as f64,
                pages_per_op: pg as f64 / n_r as f64,
                hit_pct: 100.0 * hits as f64 / (hits + misses).max(1) as f64,
            };
            if is4 {
                rec_4.push(s);
            } else {
                rec_16.push(s);
            }
            drop(m);
        }
    }

    print_comparison("memory::entity_facts", median_sample(facts_4), median_sample(facts_16));
    print_comparison("memory::episodes (scan)", median_sample(eps_4), median_sample(eps_16));
    print_comparison("memory::recall (hybrid)", median_sample(rec_4), median_sample(rec_16));
    let _ = std::fs::remove_dir_all(&root);
}
