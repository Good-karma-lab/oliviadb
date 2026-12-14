// SPDX-License-Identifier: Apache-2.0
//! Elle serializability workload for case (e) of issue 208: concurrent DL/I transactions
//! concentrated under ONE hot root record (`R001`) across sibling child branches (`BR_A`,
//! `BR_B`) while DL/I read-ahead/prefetch holders (`GN`, `GU`+`GNP`, `GHNP`, spec
//! `dli-programs.md` 3.6) are actively prefetching and being taken back (`DLI_TAKE_BACK`).
//!
//! Writes an Elle EDN history (`list-append` or `rw-register`) checked by `elle-cli` for
//! `:serializable` and `:strict-serializable`.
//!
//! Usage:
//!   elle_hotroot_dli --model list-append --lock-level record  --out h.edn
//!   elle_hotroot_dli --model rw-register --lock-level segment --out h.edn

use oliviadb_core::Options as DbOptions;
use oliviadb_core::rng::Rng;
use oliviadb_core::sim::SimVfs;
use oliviadb_dli::system::LockLevel;
use oliviadb_dli::{Runtime, Status, System};
use oliviadb_dli_serve::{Batch, Engine, Options, Scheduled};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PAYLOAD: usize = 4096;
const SEG_BYTES: usize = 4 + PAYLOAD;

const DBD: &str = "         DBD   NAME=HOTDB,ACCESS=(HIDAM,VSAM)
         SEGM  NAME=ROOT,PARENT=0,BYTES=12
         FIELD NAME=(RK,SEQ,U),BYTES=4,START=1
         SEGM  NAME=BR_A,PARENT=ROOT,BYTES=4100
         FIELD NAME=(AK,SEQ,U),BYTES=4,START=1
         SEGM  NAME=BR_B,PARENT=ROOT,BYTES=4100
         FIELD NAME=(BK,SEQ,U),BYTES=4,START=1
";

/// Four database PCBs on HOTDB so a transaction touching up to four distinct child keys
/// keeps every PCB positioned on its segment (holding its share/exclusive lock) until the
/// sync point: strict two-phase locking under both Record and Segment lock levels.
const PSB: &str = "         PCB   TYPE=DB,DBDNAME=HOTDB,PROCOPT=A,KEYLEN=8
         SENSEG NAME=ROOT,PARENT=0
         SENSEG NAME=BR_A,PARENT=ROOT
         SENSEG NAME=BR_B,PARENT=ROOT
         PCB   TYPE=DB,DBDNAME=HOTDB,PROCOPT=A,KEYLEN=8
         SENSEG NAME=ROOT,PARENT=0
         SENSEG NAME=BR_A,PARENT=ROOT
         SENSEG NAME=BR_B,PARENT=ROOT
         PCB   TYPE=DB,DBDNAME=HOTDB,PROCOPT=A,KEYLEN=8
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Model {
    ListAppend,
    RwRegister,
}

#[derive(Clone)]
enum MicroOp {
    Read(usize, Option<ReadVal>),
    Append(usize, u64),
    Write(usize, u64),
}

#[derive(Clone)]
enum ReadVal {
    List(Vec<u64>),
    Reg(Option<u64>),
}

struct Args {
    model: Model,
    lock_level: LockLevel,
    clients: usize,
    readers: usize,
    txns: usize,
    keys: usize,
    seed: u64,
    out: String,
}

fn parse_args() -> Args {
    let mut model = Model::ListAppend;
    let mut lock_level = LockLevel::Record;
    let mut clients = 8usize;
    let mut readers = 4usize;
    let mut txns = 600usize;
    let mut keys = 12usize;
    let mut seed = 1u64;
    let mut out = String::new();
    let argv: Vec<String> = std::env::args().collect();
    let mut i = 1;
    while i < argv.len() {
        match argv[i].as_str() {
            "--model" => {
                i += 1;
                model = match argv[i].as_str() {
                    "list-append" => Model::ListAppend,
                    "rw-register" => Model::RwRegister,
                    other => panic!("unknown --model {other}"),
                };
            }
            "--lock-level" => {
                i += 1;
                lock_level = match argv[i].as_str() {
                    "record" => LockLevel::Record,
                    "segment" => LockLevel::Segment,
                    other => panic!("unknown --lock-level {other}"),
                };
            }
            "--clients" => {
                i += 1;
                clients = argv[i].parse().unwrap();
            }
            "--readers" => {
                i += 1;
                readers = argv[i].parse().unwrap();
            }
            "--txns" => {
                i += 1;
                txns = argv[i].parse().unwrap();
            }
            "--keys" => {
                i += 1;
                keys = argv[i].parse().unwrap();
            }
            "--seed" => {
                i += 1;
                seed = argv[i].parse().unwrap();
            }
            "--out" => {
                i += 1;
                out = argv[i].clone();
            }
            other => panic!("unknown arg {other}"),
        }
        i += 1;
    }
    assert!(!out.is_empty(), "--out is required");
    assert!(keys >= 4, "--keys must be >= 4");
    Args { model, lock_level, clients, readers, txns, keys, seed, out }
}

fn root_ssa(r: usize) -> Vec<u8> {
    format!("ROOT    (RK      = R{r:03})").into_bytes()
}

fn child_seg(k: usize) -> (&'static str, &'static str, String) {
    if k.is_multiple_of(2) { ("BR_A", "AK", format!("A{:03}", k / 2)) } else { ("BR_B", "BK", format!("B{:03}", k / 2)) }
}

fn child_ssa(k: usize) -> Vec<u8> {
    let (seg, fld, key) = child_seg(k);
    format!("{seg:<8}({fld:<8}= {key})").into_bytes()
}

fn encode_child(k: usize, val: &str) -> Vec<u8> {
    let (_, _, key) = child_seg(k);
    let mut buf = vec![b' '; SEG_BYTES];
    buf[..4].copy_from_slice(key.as_bytes());
    let vb = val.as_bytes();
    assert!(vb.len() <= PAYLOAD, "segment payload overflow for key {k}: {} bytes", vb.len());
    buf[4..4 + vb.len()].copy_from_slice(vb);
    buf
}

fn decode_val(io: &[u8]) -> String {
    String::from_utf8_lossy(&io[4..]).trim().to_string()
}

fn format_op(op: &MicroOp) -> String {
    match op {
        MicroOp::Read(k, None) => format!("[:r {k} nil]"),
        MicroOp::Read(k, Some(ReadVal::List(v))) => {
            let elems: Vec<String> = v.iter().map(u64::to_string).collect();
            format!("[:r {k} [{}]]", elems.join(" "))
        }
        MicroOp::Read(k, Some(ReadVal::Reg(None))) => format!("[:r {k} nil]"),
        MicroOp::Read(k, Some(ReadVal::Reg(Some(v)))) => format!("[:r {k} {v}]"),
        MicroOp::Append(k, v) => format!("[:append {k} {v}]"),
        MicroOp::Write(k, v) => format!("[:w {k} {v}]"),
    }
}

fn format_ops(ops: &[MicroOp]) -> String {
    let parts: Vec<String> = ops.iter().map(format_op).collect();
    format!("[{}]", parts.join(" "))
}

fn build_engine(lock_level: LockLevel, keys: usize, seed: u64) -> Arc<Engine> {
    let dir = std::env::temp_dir().join(format!("olv-elle-dli-{}-{}", std::process::id(), seed));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("hotdb.dbd"), DBD).unwrap();
    std::fs::write(dir.join("hotpsb.psb"), PSB).unwrap();
    let mut sys = System::open(SimVfs::new(seed), "sys", DbOptions::default()).unwrap();
    sys.lock_level = lock_level;
    let e = Engine::new(sys, Options { libraries: vec![dir.clone()], lock_timeout: Some(Duration::from_secs(5)), ..Options::default() }).unwrap();
    let _ = std::fs::remove_dir_all(&dir);

    let mut p = e.schedule("HOTPSB", RT, Batch::default()).unwrap();
    for r in 0..3 {
        let mut a = vec![format!("R{r:03}00000000").into_bytes(), b"ROOT     ".to_vec()];
        assert_eq!(e.call(&mut p, b"ISRT", 1, None, &mut a, None).unwrap().status, Status::OK);
        if r == 1 {
            for k in 0..keys {
                let (seg, _, _) = child_seg(k);
                let mut a = vec![encode_child(k, ""), root_ssa(1), format!("{seg:<8} ").into_bytes()];
                assert_eq!(e.call(&mut p, b"ISRT", 1, None, &mut a, None).unwrap().status, Status::OK);
            }
        } else {
            // One child on neighbor roots so GN sweeps walk across R000 -> R001 -> R002.
            let mut a = vec![encode_child(0, ""), root_ssa(r), b"BR_A     ".to_vec()];
            assert_eq!(e.call(&mut p, b"ISRT", 1, None, &mut a, None).unwrap().status, Status::OK);
        }
    }
    e.commit(&mut p, true, None).unwrap();
    e
}

fn client_with_revoker(e: &Arc<Engine>, revokes_total: &Arc<AtomicU64>) -> (Scheduled, Arc<AtomicUsize>) {
    let mut s = e.schedule("HOTPSB", RT, Batch::default()).unwrap();
    let given = Arc::new(AtomicUsize::new(0));
    let (g, rev, w) = (given.clone(), revokes_total.clone(), Arc::downgrade(e));
    e.set_revoker(
        &mut s,
        Arc::new(move |r| {
            rev.fetch_add(1, Ordering::Relaxed);
            let (n, w) = (g.load(Ordering::SeqCst), w.clone());
            std::thread::spawn(move || {
                if let Some(e) = w.upgrade() {
                    e.revoked(r, n);
                }
            });
        }),
    );
    (s, given)
}

fn run_dli_txn(e: &Arc<Engine>, model: Model, ops: &[MicroOp]) -> Result<Vec<MicroOp>, String> {
    let mut p = e.schedule("HOTPSB", RT, Batch::default()).map_err(|r| r.error)?;
    // Assign one distinct DB PCB (1..=4) per distinct key touched so locks stay held until commit.
    let distinct: Vec<usize> = ops
        .iter()
        .map(|o| match o {
            MicroOp::Read(k, _) | MicroOp::Append(k, _) | MicroOp::Write(k, _) => *k,
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(distinct.len() <= 4);
    let mut pcb_of: BTreeMap<usize, usize> = BTreeMap::new();
    for (idx, &k) in distinct.iter().enumerate() {
        pcb_of.insert(k, idx + 1);
    }
    let written_keys: BTreeSet<usize> = ops
        .iter()
        .filter_map(|o| match o {
            MicroOp::Append(k, _) | MicroOp::Write(k, _) => Some(*k),
            MicroOp::Read(_, _) => None,
        })
        .collect();

    let mut cur: BTreeMap<usize, String> = BTreeMap::new();
    let mut done = Vec::with_capacity(ops.len());
    for op in ops {
        let k = match op {
            MicroOp::Read(k, _) | MicroOp::Append(k, _) | MicroOp::Write(k, _) => *k,
        };
        if let std::collections::btree_map::Entry::Vacant(ent) = cur.entry(k) {
            let pcb = pcb_of[&k];
            let func = if written_keys.contains(&k) { b"GHU " } else { b"GU  " };
            let mut a = vec![vec![0u8; SEG_BYTES], root_ssa(1), child_ssa(k)];
            let c = match e.call(&mut p, func, pcb, None, &mut a, None) {
                Ok(c) => c,
                Err(r) => return Err(r.error),
            };
            if c.status != Status::OK || c.abend.is_some() {
                return Err(format!("{:?}/{:?}", c.status, c.abend));
            }
            ent.insert(decode_val(&a[0]));
        }
        match op {
            MicroOp::Read(k, _) => {
                let s = &cur[k];
                let rv = match model {
                    Model::ListAppend => {
                        let list = if s.is_empty() { vec![] } else { s.split_whitespace().map(|x| x.parse::<u64>().unwrap()).collect() };
                        ReadVal::List(list)
                    }
                    Model::RwRegister => ReadVal::Reg(if s.is_empty() { None } else { Some(s.parse::<u64>().unwrap()) }),
                };
                done.push(MicroOp::Read(*k, Some(rv)));
            }
            MicroOp::Append(k, v) => {
                let next = {
                    let s = &cur[k];
                    if s.is_empty() { v.to_string() } else { format!("{s} {v}") }
                };
                cur.insert(*k, next);
                done.push(MicroOp::Append(*k, *v));
            }
            MicroOp::Write(k, v) => {
                cur.insert(*k, v.to_string());
                done.push(MicroOp::Write(*k, *v));
            }
        }
    }

    for k in &written_keys {
        let pcb = pcb_of[k];
        let mut a = vec![encode_child(*k, &cur[k])];
        let c = match e.call(&mut p, b"REPL", pcb, None, &mut a, None) {
            Ok(c) => c,
            Err(r) => return Err(r.error),
        };
        if c.status != Status::OK || c.abend.is_some() {
            return Err(format!("REPL {:?}/{:?}", c.status, c.abend));
        }
    }

    if let Err(r) = e.commit(&mut p, true, None) {
        return Err(r.error);
    }
    Ok(done)
}

fn log_op(history: &Arc<Mutex<Vec<String>>>, t0: Instant, typ: &str, proc_id: usize, ops: &[MicroOp], err: Option<&str>) {
    let mut h = history.lock().unwrap();
    let idx = h.len();
    let ns = t0.elapsed().as_nanos();
    let mut line = format!("{{:type {typ}, :f :txn, :value {}, :process {proc_id}, :index {idx}, :time {ns}", format_ops(ops));
    if let Some(e) = err {
        line.push_str(&format!(", :error {:?}", e));
    }
    line.push('}');
    h.push(line);
}

fn main() {
    let args = parse_args();
    let e = build_engine(args.lock_level, args.keys, args.seed);
    let stop = Arc::new(AtomicBool::new(false));
    let revokes_total = Arc::new(AtomicU64::new(0));
    let prefetches_total = Arc::new(AtomicU64::new(0));

    // Prime one GN root-sweep read-ahead holder from R000 across the hot root R001 before
    // workers start so Record locking is guaranteed to exercise DLI_TAKE_BACK on R001.
    let mut primed = {
        let (mut r, given) = client_with_revoker(&e, &revokes_total);
        let mut a = vec![vec![0u8; 12], b"ROOT     ".to_vec()];
        assert_eq!(e.call(&mut r, b"GN  ", 1, None, &mut a, None).unwrap().status, Status::OK);
        let ahead = e.read_ahead(&mut r, b"GN  ", 1, &a[0], &a[1..], 16, 1 << 20);
        assert!(!ahead.is_empty(), "primed GN read-ahead did not prefetch R001");
        prefetches_total.fetch_add(1, Ordering::Relaxed);
        given.store(0, Ordering::SeqCst);
        r
    };

    // Active DL/I read-ahead/prefetch holder threads (GN across roots, GU+GNP under R001,
    // and GHNP hold walks under R001), all wired with revokers for DLI_TAKE_BACK.
    let mut reader_handles = Vec::new();
    for rid in 0..args.readers {
        let (e, stop, rev, pf) = (e.clone(), stop.clone(), revokes_total.clone(), prefetches_total.clone());
        reader_handles.push(std::thread::spawn(move || {
            let mut rng = Rng::new(args.seed * 10_000 + rid as u64 + 1);
            while !stop.load(Ordering::Relaxed) {
                let (mut r, given) = client_with_revoker(&e, &rev);
                let mode = if args.lock_level == LockLevel::Record && rid.is_multiple_of(2) {
                    // Under Record locking, GN sweeps from R000 prefetch R001 as read-ahead-only
                    // so concurrent writers on R001 trigger DLI_TAKE_BACK (spec/dli-programs.md 3.6).
                    0
                } else {
                    rng.below(3)
                };
                let ahead_len = match mode {
                    0 => {
                        // GN root sweep from R000 across the hot root R001 to R002.
                        let mut a = vec![vec![0u8; 12], b"ROOT     ".to_vec()];
                        if e.call(&mut r, b"GN  ", 1, None, &mut a, None).is_ok_and(|c| c.status == Status::OK) {
                            let res = e.read_ahead(&mut r, b"GN  ", 1, &a[0], &a[1..], 16, 1 << 20);
                            res.len()
                        } else {
                            0
                        }
                    }
                    1 => {
                        // GU R001 + GNP read-ahead across sibling branches BR_A and BR_B.
                        let mut a = vec![vec![0u8; 12], root_ssa(1)];
                        if e.call(&mut r, b"GU  ", 1, None, &mut a, None).is_ok_and(|c| c.status == Status::OK) {
                            let res = e.read_ahead(&mut r, b"GU  ", 1, &a[0], &a[1..], 32, 1 << 20);
                            res.len()
                        } else {
                            0
                        }
                    }
                    _ => {
                        // GHNP hold-walk read-ahead under R001 across BR_A / BR_B.
                        let mut g = vec![vec![0u8; 12], root_ssa(1)];
                        if e.call(&mut r, b"GU  ", 1, None, &mut g, None).is_ok_and(|c| c.status == Status::OK) {
                            let mut a = vec![vec![0u8; SEG_BYTES]];
                            if e.call(&mut r, b"GHNP", 1, None, &mut a, None).is_ok_and(|c| c.status == Status::OK) {
                                let res = e.read_ahead(&mut r, b"GHNP", 1, &a[0], &[], 32, 1 << 20);
                                res.len()
                            } else {
                                0
                            }
                        } else {
                            0
                        }
                    }
                };
                if ahead_len > 0 {
                    pf.fetch_add(1, Ordering::Relaxed);
                    // Hold the prefetched batch briefly while writers contend on R001 so
                    // DLI_TAKE_BACK fires under real concurrency.
                    let serve = if mode == 0 { 0 } else { (rng.below(3) as usize).min(ahead_len.saturating_sub(1)) };
                    given.store(serve, Ordering::SeqCst);
                    std::thread::yield_now();
                    std::thread::sleep(Duration::from_micros(if mode == 0 { 1000 } else { 250 }));
                    e.settle_ahead(&mut r, Some(serve));
                }
                let _ = e.commit(&mut r, true, None);
            }
        }));
    }

    let history: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let counter = Arc::new(AtomicU64::new(0));
    let ok_count = Arc::new(AtomicU64::new(0));
    let fail_count = Arc::new(AtomicU64::new(0));
    let t0 = Instant::now();

    let per = args.txns / args.clients;
    let mut workers = Vec::new();
    for p in 0..args.clients {
        let (e, history, counter, ok_c, fail_c) = (e.clone(), history.clone(), counter.clone(), ok_count.clone(), fail_count.clone());
        let model = args.model;
        let keys = args.keys;
        let seed = args.seed;
        workers.push(std::thread::spawn(move || {
            let mut rng = Rng::new(seed * 1000 + p as u64 + 1);
            for _ in 0..per {
                let n = 1 + (rng.below(4.min(keys as u64)) as usize);
                let mut pool: Vec<usize> = (0..keys).collect();
                let mut chosen = Vec::with_capacity(n);
                for _ in 0..n {
                    let j = rng.below(pool.len() as u64) as usize;
                    chosen.push(pool.swap_remove(j));
                }
                let mut ops = Vec::new();
                for k in chosen {
                    let m = 1 + (rng.below(2) as usize);
                    for _ in 0..m {
                        if rng.below(2) == 0 {
                            ops.push(MicroOp::Read(k, None));
                        } else {
                            let v = counter.fetch_add(1, Ordering::Relaxed) + 1;
                            match model {
                                Model::ListAppend => ops.push(MicroOp::Append(k, v)),
                                Model::RwRegister => ops.push(MicroOp::Write(k, v)),
                            }
                        }
                    }
                }
                // Shuffle ops
                for i in (1..ops.len()).rev() {
                    let j = rng.below((i + 1) as u64) as usize;
                    ops.swap(i, j);
                }
                log_op(&history, t0, ":invoke", p, &ops, None);
                match run_dli_txn(&e, model, &ops) {
                    Ok(done) => {
                        ok_c.fetch_add(1, Ordering::Relaxed);
                        log_op(&history, t0, ":ok", p, &done, None);
                    }
                    Err(err) => {
                        fail_c.fetch_add(1, Ordering::Relaxed);
                        log_op(&history, t0, ":fail", p, &ops, Some(&err));
                    }
                }
            }
        }));
    }

    for w in workers {
        w.join().unwrap();
    }
    e.settle_ahead(&mut primed, None);
    let _ = e.commit(&mut primed, true, None);
    stop.store(true, Ordering::Relaxed);
    for r in reader_handles {
        r.join().unwrap();
    }

    let lines = history.lock().unwrap();
    let mut f = BufWriter::new(File::create(&args.out).unwrap());
    for line in lines.iter() {
        writeln!(f, "{line}").unwrap();
    }
    f.flush().unwrap();

    let lvl = match args.lock_level {
        LockLevel::Record => "record",
        LockLevel::Segment => "segment",
    };
    let mdl = match args.model {
        Model::ListAppend => "list-append",
        Model::RwRegister => "rw-register",
    };
    let ok = ok_count.load(Ordering::Relaxed);
    let fail = fail_count.load(Ordering::Relaxed);
    let pf = prefetches_total.load(Ordering::Relaxed);
    let rev = revokes_total.load(Ordering::Relaxed);
    println!("hotroot dli({lvl}) {mdl}: {} txns, ok {ok}, fail {fail} | prefetches={pf} revocations={rev}", ok + fail);
    assert!(ok > 0, "no DL/I transactions committed");
    assert!(pf > 0, "read-ahead holders produced no prefetches");
    assert!(rev > 0, "read-ahead holders saw no revocations (DLI_TAKE_BACK)");
}
