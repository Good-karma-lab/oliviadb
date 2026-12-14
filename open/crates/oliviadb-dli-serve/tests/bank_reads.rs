// SPDX-License-Identifier: Apache-2.0
//! Block-device reads of retrievals on a bank-shaped database (bench/bank-scale), counted
//! at the file-system boundary with a cache far smaller than the data. The expectations are
//! the engine's own design (a warm repeat of the same retrievals is served by the block
//! cache: no reads), not a reference's output.
//!
//! `BANK_CUSTOMERS` (default 600) sets the size; `--nocapture` prints the counts.

use oliviadb_core::Options as DbOptions;
use oliviadb_core::error::Result as CoreResult;
use oliviadb_core::vfs::{OsVfs, StoreLock, VFile, Vfs};
use oliviadb_dli::{Runtime, Status, System};
use oliviadb_dli_serve::{Batch, Called, Engine, Options, Scheduled};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const RT: Runtime = Runtime::ASCII_LE;

/// (label, file extension, read length) -> (reads, bytes).
type ByKind = std::collections::BTreeMap<(&'static str, String, usize), (u64, u64)>;

#[derive(Default)]
struct Counts {
    bytes: AtomicU64,
    reads: AtomicU64,
    /// Reads by length (for the shape of a cold retrieval).
    sizes: std::sync::Mutex<std::collections::BTreeMap<usize, u64>>,
    /// 4 KiB pages (file, page) touched since the last [`Counts::end_op`], and the sum of their
    /// numbers over the operations ended: what a disk reads for the retrievals, page-aligned.
    touched: std::sync::Mutex<std::collections::HashSet<(u64, u64)>>,
    pages: AtomicU64,
    /// Reads by (label of the calling thread's current call, file extension, length): (reads, bytes).
    by: std::sync::Mutex<ByKind>,
}

thread_local! {
    /// What the test thread is doing ("bg": any other thread, a flush or compaction of the store).
    static LABEL: std::cell::Cell<&'static str> = const { std::cell::Cell::new("bg") };
}

/// This thread's CPU time in nanoseconds (what the host's load does not change).
#[cfg(unix)]
fn thread_cpu_ns() -> u64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` is a valid timespec the call fills.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    ts.tv_sec as u64 * 1_000_000_000 + ts.tv_nsec as u64
}

/// Without a per-thread CPU clock (Windows here) the wall clock stands in; the figure is then
/// load dependent.
#[cfg(not(unix))]
fn thread_cpu_ns() -> u64 {
    use std::sync::OnceLock;
    use std::time::Instant;
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

fn label(l: &'static str) {
    LABEL.with(|c| c.set(l));
}

impl Counts {
    /// Print and clear the reads by label, file kind and length since the last call.
    fn report(&self, what: &str, ops: u64) {
        let mut m = self.by.lock().unwrap();
        let mut agg: std::collections::BTreeMap<(&str, &str, &str), (u64, u64)> = Default::default();
        for ((l, ext, len), (n, b)) in m.iter() {
            let class = if *len < 512 { "small(filter)" } else { "block/partition" };
            let e = agg.entry((l, ext.as_str(), class)).or_default();
            e.0 += n;
            e.1 += b;
        }
        for ((l, ext, class), (n, b)) in agg {
            eprintln!("  {what}: {l:<7} .{ext:<5} {class:<16}: {:.3} reads, {:.0} B per update", n as f64 / ops as f64, b as f64 / ops as f64);
        }
        m.clear();
    }
}

impl Counts {
    fn end_op(&self) {
        let mut t = self.touched.lock().unwrap();
        self.pages.fetch_add(t.len() as u64, Ordering::Relaxed);
        t.clear();
    }
}

struct CountFile(Box<dyn VFile>, Arc<Counts>, u64, String);
impl VFile for CountFile {
    fn len(&self) -> CoreResult<u64> {
        self.0.len()
    }
    fn read_at(&self, off: u64, buf: &mut [u8]) -> CoreResult<()> {
        self.1.bytes.fetch_add(buf.len() as u64, Ordering::Relaxed);
        self.1.reads.fetch_add(1, Ordering::Relaxed);
        {
            let l = LABEL.with(|c| c.get());
            let mut m = self.1.by.lock().unwrap();
            let e = m.entry((l, self.3.clone(), buf.len())).or_default();
            e.0 += 1;
            e.1 += buf.len() as u64;
        }
        *self.1.sizes.lock().unwrap().entry(buf.len()).or_default() += 1;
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

fn ext(p: &str) -> String {
    p.rsplit('.').next().unwrap_or("").to_string()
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
        Ok(Box::new(CountFile(OsVfs.create(p)?, self.0.clone(), path_id(p), ext(p))))
    }
    fn open(&self, p: &str) -> CoreResult<Box<dyn VFile>> {
        Ok(Box::new(CountFile(OsVfs.open(p)?, self.0.clone(), path_id(p), ext(p))))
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

fn ssa(seg: &str, field: &str, v: &str) -> Vec<u8> {
    format!("{seg:<8}({field:<8}= {v})").into_bytes()
}
fn cust(i: u64) -> String {
    format!("C{i:09}")
}
fn acct(i: u64, j: u64) -> String {
    format!("A{i:08}{j:03}")
}
fn txn(t: u64) -> String {
    format!("{t:06}")
}

struct Rig {
    e: Arc<Engine>,
    counts: Arc<Counts>,
    customers: u64,
}

fn call(e: &Engine, p: &mut Scheduled, pcb: usize, f: &[u8], areas: &mut [Vec<u8>]) -> Called {
    e.call(p, f, pcb, None, areas, None).unwrap()
}

fn io(key: &str, len: usize) -> Vec<u8> {
    let mut v = vec![b'x'; len];
    v[..key.len()].copy_from_slice(key.as_bytes());
    v
}

/// BANK2DB with ACCOUNT in a data set group of its own and its dependents (TXN, TXNLEG, STMT) in
/// another, the customer, address and card segments staying in the primary group.
fn grouped_dbd(src: &str) -> String {
    src.replace("         SEGM  NAME=CUSTOMER", "         DATASET DD1=PRIM\n         SEGM  NAME=CUSTOMER")
        .replace("         SEGM  NAME=ACCOUNT", "         DATASET DD1=ACCTS\n         SEGM  NAME=ACCOUNT")
        .replace("         SEGM  NAME=TXN,", "         DATASET DD1=DEP\n         SEGM  NAME=TXN,")
}

fn rig(customers: u64, cache: usize) -> Rig {
    rig_with(customers, cache, std::env::var("BANK_GROUPS").is_ok_and(|v| v == "1"))
}

fn rig_with(customers: u64, cache: usize, groups: bool) -> Rig {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("olv-bank-{}-{}", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&dir);
    let lib = dir.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let dbd = include_str!("../../../../bench/bank-scale/harness/lib/BANK2DB.dbd");
    std::fs::write(lib.join("bank2db.dbd"), if groups { grouped_dbd(dbd) } else { dbd.to_string() }).unwrap();
    std::fs::write(lib.join("bank2psb.psb"), include_str!("../../../../bench/bank-scale/harness/lib/BANK2PSB.psb")).unwrap();
    std::fs::write(lib.join("bank2rd.psb"), include_str!("../../../../bench/bank-scale/harness/lib/BANK2RD.psb")).unwrap();
    let counts = Arc::new(Counts::default());
    // The DL/I store's options (block size included); BANK_BLOCK overrides it to compare.
    let mut opts = DbOptions { sync: std::env::var("BANK_SYNC").is_ok(), ..oliviadb_dli::store_options(Some(cache)) };
    if let Some(b) = std::env::var("BANK_BLOCK").ok().and_then(|v| v.parse().ok()) {
        opts.block_size = b;
    }
    let store = dir.join("store");
    std::fs::create_dir_all(&store).unwrap();
    let sys = System::open(Arc::new(CountVfs(counts.clone())), store.to_str().unwrap(), opts).unwrap();
    let e = Engine::new(sys, Options { libraries: vec![lib], ..Options::default() }).unwrap();
    let mut p = e.schedule("BANK2PSB", RT, Batch::default()).unwrap();
    let isrt = |p: &mut Scheduled, mut a: Vec<Vec<u8>>| {
        let c = call(&e, p, 1, b"ISRT", &mut a);
        assert_eq!(c.status, Status::OK, "{:?}", c.error);
    };
    for i in 0..customers {
        let c = cust(i);
        let cs = ssa("CUSTOMER", "CUSTNO", &c);
        isrt(&mut p, vec![io(&c, 200), b"CUSTOMER ".to_vec()]);
        for a in 0..2 {
            isrt(&mut p, vec![io(&format!("{a:02}"), 80), cs.clone(), b"ADDRESS  ".to_vec()]);
        }
        for k in 0..2 {
            isrt(&mut p, vec![io(&format!("{k:04}"), 60), cs.clone(), b"CARD     ".to_vec()]);
        }
        for j in 0..3 {
            let a = acct(i, j);
            let mut ai = io(&a, 120);
            ai[12..27].copy_from_slice(b"000000000000000");
            isrt(&mut p, vec![ai, cs.clone(), b"ACCOUNT  ".to_vec()]);
            let asa = ssa("ACCOUNT", "ACCTNO", &a);
            for t in 0..8 {
                let tn = txn(t);
                isrt(&mut p, vec![io(&tn, 80), cs.clone(), asa.clone(), b"TXN      ".to_vec()]);
                let tsa = ssa("TXN", "TXNNO", &tn);
                for l in 0..2 {
                    isrt(&mut p, vec![io(&format!("{l:02}"), 40), cs.clone(), asa.clone(), tsa.clone(), b"TXNLEG   ".to_vec()]);
                }
            }
            for m in 0..2 {
                isrt(&mut p, vec![io(&txn(m), 60), cs.clone(), asa.clone(), b"STMT     ".to_vec()]);
            }
        }
        if i % 50 == 49 {
            e.commit(&mut p, false, None).unwrap();
        }
    }
    e.commit(&mut p, true, None).unwrap();
    e.with_system(|s| {
        for ix in 0..s.db_count() {
            s.db_mut(ix).flush().unwrap();
            s.db_mut(ix).compact_full().unwrap();
        }
    });
    Rig { e, counts, customers }
}

/// A deterministic spread of customers.
fn pick(r: &Rig, n: u64) -> u64 {
    n.wrapping_mul(2654435761) % r.customers
}

fn gu_deep(r: &Rig, p: &mut Scheduled, pcb: usize, i: u64, t: u64) -> Status {
    let mut a = vec![vec![0u8; 200], ssa("CUSTOMER", "CUSTNO", &cust(i)), ssa("ACCOUNT", "ACCTNO", &acct(i, 0)), ssa("TXN", "TXNNO", &txn(t))];
    call(&r.e, p, pcb, b"GU  ", &mut a).status
}

fn gu_root(r: &Rig, p: &mut Scheduled, pcb: usize, i: u64) -> Status {
    let mut a = vec![vec![0u8; 200], ssa("CUSTOMER", "CUSTNO", &cust(i))];
    call(&r.e, p, pcb, b"GU  ", &mut a).status
}

fn measure(r: &Rig, f: impl Fn(&mut Scheduled, u64), ops: u64) -> (u64, u64) {
    let mut p = r.e.schedule("BANK2RD", RT, Batch::default()).unwrap();
    let (b0, n0) = (r.counts.bytes.load(Ordering::Relaxed), r.counts.reads.load(Ordering::Relaxed));
    for n in 0..ops {
        f(&mut p, n);
        r.counts.end_op();
    }
    ((r.counts.bytes.load(Ordering::Relaxed) - b0) / ops, (r.counts.reads.load(Ordering::Relaxed) - n0) * 1000 / ops)
}

/// The bench's reads2 on a cache a few times smaller than the data: two random customers per
/// operation, one through each PCB. Repeating the same operations finds every block in the cache
/// (with 16 KiB blocks, 600 customers' blocks do not fit 3 MiB and a repeat read as much as the
/// first pass, whichever PCB), and a cold operation reads a few KB, not tens.
#[test]
fn a_repeat_of_retrievals_through_two_pcbs_reads_nothing_and_cold_reads_little() {
    let r = rig(3000, 6 << 20);
    let run = |p: &mut Scheduled, n: u64| {
        assert_eq!(gu_root(&r, p, 1, pick(&r, 2 * n)), Status::OK);
        assert_eq!(gu_deep(&r, p, 2, pick(&r, 2 * n + 1), n % 4), Status::OK);
    };
    let cold = measure(&r, run, 300);
    let warm = measure(&r, run, 300);
    eprintln!("cold {} B/op ({} reads/1000 ops), warm {} B/op ({} reads/1000 ops)", cold.0, cold.1, warm.0, warm.1);
    assert!(warm.0 < 512, "a repeat read {} bytes per operation", warm.0);
    assert!(cold.0 < 16 << 10, "a cold operation of two retrievals read {} bytes", cold.0);
}

/// A cold GU of a random customer (root, and the deepest segment): reads per call by length, on
/// a cache far smaller than the data. `BANK_BLOCK` sets the block size, `BANK_CUSTOMERS` the size.
#[test]
#[ignore = "sizes: BANK_CUSTOMERS, BANK_CACHE_MB, BANK_OPS, BANK_BLOCK; prints"]
fn cold_gu_shape() {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let r = rig(env("BANK_CUSTOMERS", 20000), (env("BANK_CACHE_MB", 2) as usize) << 20);
    let ops = env("BANK_OPS", 3000);
    for (name, deep) in [("root", false), ("deep", true)] {
        let f = |p: &mut Scheduled, n: u64| {
            let st = if deep { gu_deep(&r, p, 2, pick(&r, n), n % 4) } else { gu_root(&r, p, 1, pick(&r, n)) };
            assert_eq!(st, Status::OK);
        };
        measure(&r, f, ops / 3);
        r.counts.sizes.lock().unwrap().clear();
        let p0 = r.counts.pages.load(Ordering::Relaxed);
        let (b, rd) = measure(&r, f, ops);
        let pages = (r.counts.pages.load(Ordering::Relaxed) - p0) as f64 / ops as f64;
        let sz = r.counts.sizes.lock().unwrap();
        let big: u64 = sz.range(1000..).map(|(_, n)| n).sum();
        eprintln!(
            "{name}: {b} B/GU requested, {pages:.2} pages = {:.1} KB/GU page-aligned, {} reads/GU ({} of 1000+ bytes per GU)",
            pages * 4.096,
            rd as f64 / 1000.0,
            big as f64 / ops as f64
        );
    }
}

/// The bench's reads2: per operation two random customers, one through each PCB.
#[test]
#[ignore = "sizes: BANK_CUSTOMERS, BANK_CACHE_MB, BANK_OPS; prints"]
fn reads2_shape() {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let customers = env("BANK_CUSTOMERS", 12000);
    let r = rig(customers, (env("BANK_CACHE_MB", 20) as usize) << 20);
    let ops = env("BANK_OPS", 1500);
    let run1 = |p: &mut Scheduled, n: u64| {
        assert_eq!(gu_root(&r, p, 1, pick(&r, 2 * n)), Status::OK);
        assert_eq!(gu_deep(&r, p, 2, pick(&r, 2 * n + 1), n % 4), Status::OK);
    };
    let run_gu = |p: &mut Scheduled, n: u64| {
        assert_eq!(gu_root(&r, p, 1, pick(&r, 2 * n)), Status::OK);
        assert_eq!(gu_deep(&r, p, 1, pick(&r, 2 * n + 1), n % 4), Status::OK);
    };
    for (name, f) in [("pcb1+pcb2", &run1 as &dyn Fn(&mut Scheduled, u64)), ("pcb1 only", &run_gu)] {
        let cold = measure(&r, f, ops);
        let warm = measure(&r, f, ops);
        eprintln!("{name}: cold {} B/op, warm {} B/op ({} reads/1000 ops)", cold.0, warm.0, warm.1);
    }
}

/// The bench's batch-update: GHN through the accounts, REPL each, a sync point every 100. Prints
/// microseconds per update (this thread's wall time, so the engine's CPU) for profiling.
#[test]
#[ignore = "sizes: BANK_CUSTOMERS, BANK_CACHE_MB, BANK_OPS, BANK_SYNC; prints"]
fn batch_update_shape() {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let r = rig(env("BANK_CUSTOMERS", 12000), (env("BANK_CACHE_MB", 64) as usize) << 20);
    let ops = env("BANK_OPS", 30000);
    for pass in 0..3 {
        let mut p = r.e.schedule("BANK2PSB", RT, Batch::default()).unwrap();
        let mut buf = vec![0u8; 200];
        let mut a = vec![buf, ssa("CUSTOMER", "CUSTNO", &cust(0))];
        assert_eq!(call(&r.e, &mut p, 1, b"GU  ", &mut a).status, Status::OK);
        buf = std::mem::take(&mut a[0]);
        let t0 = std::time::Instant::now();
        let b0 = r.counts.bytes.load(Ordering::Relaxed);
        for n in 1..=ops {
            let mut a = vec![buf, b"ACCOUNT  ".to_vec()];
            let c = call(&r.e, &mut p, 1, b"GHN ", &mut a);
            assert_eq!(c.status, Status::OK, "n={n} {:?}", c.error);
            buf = std::mem::take(&mut a[0]);
            buf[12 + (n as usize % 10)] = b'0' + (n % 10) as u8;
            let mut a = vec![buf];
            let c = call(&r.e, &mut p, 1, b"REPL", &mut a);
            assert_eq!(c.status, Status::OK, "n={n} {:?}", c.error);
            buf = std::mem::take(&mut a[0]);
            if n % 100 == 0 {
                let key = String::from_utf8(buf[..12].to_vec()).unwrap();
                r.e.commit(&mut p, false, None).unwrap();
                let cn: u64 = key[1..9].parse().unwrap();
                let mut g = vec![buf, ssa("CUSTOMER", "CUSTNO", &cust(cn)), ssa("ACCOUNT", "ACCTNO", &key)];
                assert_eq!(call(&r.e, &mut p, 1, b"GU  ", &mut g).status, Status::OK);
                buf = std::mem::take(&mut g[0]);
            }
        }
        let us = t0.elapsed().as_micros() as f64 / ops as f64;
        eprintln!("pass {pass}: {us:.1} us/update, {} B read/update", (r.counts.bytes.load(Ordering::Relaxed) - b0) / ops);
        r.e.commit(&mut p, true, None).unwrap();
    }
}

/// batch-update as the network server runs it: the GHNs run ahead (99 after each one the
/// program asks for), each REPL pauses the read-ahead and resumes it, a sync point every 100.
#[test]
#[ignore = "sizes: BANK_CUSTOMERS, BANK_CACHE_MB, BANK_OPS, BANK_SYNC; prints"]
fn batch_update_ahead_shape() {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let r = rig(env("BANK_CUSTOMERS", 12000), (env("BANK_CACHE_MB", 64) as usize) << 20);
    let ops = env("BANK_OPS", 30000);
    label("setup");
    for pass in 0..3 {
        let mut p = r.e.schedule("BANK2PSB", RT, Batch::default()).unwrap();
        r.e.set_revoker(&mut p, Arc::new(|_| {}));
        let mut a = vec![vec![0u8; 200], ssa("CUSTOMER", "CUSTNO", &cust(0))];
        assert_eq!(call(&r.e, &mut p, 1, b"GU  ", &mut a).status, Status::OK);
        let mut buf = std::mem::take(&mut a[0]);
        r.counts.by.lock().unwrap().clear();
        let t0 = std::time::Instant::now();
        let c0 = thread_cpu_ns();
        let b0 = r.counts.bytes.load(Ordering::Relaxed);
        let mut ahead: std::collections::VecDeque<oliviadb_dli_serve::AheadResult> = Default::default();
        let mut served = 0usize;
        let acct = b"ACCOUNT  ".to_vec();
        for n in 1..=ops {
            if let Some(x) = ahead.pop_front() {
                assert_eq!(x.called.status, Status::OK);
                buf[..x.io.len()].copy_from_slice(&x.io);
                served += 1;
            } else {
                let mut a = vec![buf, acct.clone()];
                label("GHN");
                let c = call(&r.e, &mut p, 1, b"GHN ", &mut a);
                label("other");
                assert_eq!(c.status, Status::OK, "n={n} {:?}", c.error);
                buf = std::mem::take(&mut a[0]);
                label("ahead");
                ahead = r.e.read_ahead(&mut p, b"GHN ", 1, &buf, std::slice::from_ref(&acct), 99, 1 << 20).into();
                served = 0;
            }
            buf[12 + (n as usize % 10)] = b'0' + (n % 10) as u8;
            if !ahead.is_empty() || served > 0 {
                assert_eq!(r.e.pause_ahead(&mut p, b"REPL", 1, Some(served), false), Some(true));
            }
            let mut a = vec![buf];
            label("REPL");
            let c = call(&r.e, &mut p, 1, b"REPL", &mut a);
            label("other");
            assert_eq!(c.status, Status::OK, "n={n} {:?}", c.error);
            buf = std::mem::take(&mut a[0]);
            r.e.resume_ahead(&mut p, false);
            if n % 100 == 0 {
                let key = String::from_utf8(buf[..12].to_vec()).unwrap();
                label("commit");
                r.e.commit(&mut p, false, None).unwrap();
                label("other");
                ahead.clear();
                let cn: u64 = key[1..9].parse().unwrap();
                let mut g = vec![buf, ssa("CUSTOMER", "CUSTNO", &cust(cn)), ssa("ACCOUNT", "ACCTNO", &key)];
                assert_eq!(call(&r.e, &mut p, 1, b"GU  ", &mut g).status, Status::OK);
                buf = std::mem::take(&mut g[0]);
            }
        }
        let us = t0.elapsed().as_micros() as f64 / ops as f64;
        r.counts.report(&format!("pass {pass}"), ops);
        let cpu = (thread_cpu_ns() - c0) as f64 / 1000.0 / ops as f64;
        eprintln!(
            "ahead pass {pass}: {us:.1} us/update wall, {cpu:.1} us/update thread CPU, {} B read/update",
            (r.counts.bytes.load(Ordering::Relaxed) - b0) / ops
        );
        r.e.commit(&mut p, true, None).unwrap();
    }
}

/// A warm walk over one segment type (the batch update's `GN ACCOUNT`) of a range several
/// times the cache reads nothing from disk when the type is in a group of its own: the group
/// (the accounts, a few hundred KB) fits the cache, where the clustered range does not. The
/// expectation is the design's (the walk touches the group's blocks only), not a reference's
/// output; the clustered figure is printed for comparison.
#[test]
fn a_warm_one_type_walk_over_a_range_bigger_than_the_cache_reads_nothing_with_groups() {
    let mut warm = vec![];
    for groups in [false, true] {
        let r = rig_with(1500, 2 << 20, groups);
        let mut p = r.e.schedule("BANK2PSB", RT, Batch::default()).unwrap();
        let mut per_pass = vec![];
        for _ in 0..3 {
            let mut a = vec![vec![0u8; 200], ssa("CUSTOMER", "CUSTNO", &cust(0))];
            assert_eq!(call(&r.e, &mut p, 1, b"GU  ", &mut a).status, Status::OK);
            let b0 = r.counts.bytes.load(Ordering::Relaxed);
            let mut n = 0u64;
            loop {
                let mut a = vec![vec![0u8; 200], b"ACCOUNT  ".to_vec()];
                let c = call(&r.e, &mut p, 1, b"GN  ", &mut a);
                if c.status == Status::GB {
                    break;
                }
                assert_eq!(c.status, Status::OK, "{:?}", c.error);
                n += 1;
            }
            assert_eq!(n, 1500 * 3, "every account");
            per_pass.push((r.counts.bytes.load(Ordering::Relaxed) - b0) / n);
        }
        eprintln!("groups {groups}: bytes read per account by pass {per_pass:?}");
        warm.push(per_pass[2]);
    }
    assert!(warm[1] < 64, "a warm walk over the accounts group read {} B per account", warm[1]);
}
