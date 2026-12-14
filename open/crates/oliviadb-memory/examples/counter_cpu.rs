// SPDX-License-Identifier: Apache-2.0
//! In-process probe of the counter workload (`state_update` with an `inc`, 16 shared documents,
//! n threads, durability as the server has it): CPU per op (every thread of the process) and
//! attempts per transaction. `cargo run --release -p oliviadb-memory --example counter_cpu [threads]`.
use oliviadb_memory::state::{Put, StateError, TxPolicy, apply_update};
use oliviadb_memory::{Config, Memory};
use std::sync::Arc;
use std::time::Instant;
/// CPU seconds of the process (user and system): getrusage(2) with RUSAGE_SELF (0).
#[cfg(unix)]
fn cpu() -> f64 {
    #[repr(C)]
    struct Timeval {
        sec: i64,
        #[cfg(target_os = "macos")]
        usec: i32,
        #[cfg(not(target_os = "macos"))]
        usec: i64,
    }
    #[repr(C)]
    struct Rusage {
        utime: Timeval,
        stime: Timeval,
        rest: [i64; 14],
    }
    unsafe extern "C" {
        fn getrusage(who: i32, u: *mut Rusage) -> i32;
    }
    let mut u: Rusage = unsafe { std::mem::zeroed() };
    unsafe { getrusage(0, &mut u) };
    let t = |v: &Timeval| v.sec as f64 + v.usec as f64 * 1e-6;
    t(&u.utime) + t(&u.stime)
}

/// CPU seconds of the process (user and kernel): GetProcessTimes, whose FILETIMEs count
/// 100-nanosecond units.
#[cfg(windows)]
fn cpu() -> f64 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessTimes(p: *mut std::ffi::c_void, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
    }
    let (mut c, mut e, mut k, mut u) = (0u64, 0u64, 0u64, 0u64);
    unsafe { GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u) };
    (k + u) as f64 * 1e-7
}

fn main() {
    let threads: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(16);
    let total: usize = std::env::args().nth(2).and_then(|a| a.parse().ok()).unwrap_or(16000);
    let each = total / threads.max(1);
    let d = std::env::temp_dir().join(format!("probe-ctr-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let m = Arc::new(Memory::open(Config::new(&d, oliviadb_testkit::key("master-1"))).unwrap());
    let ns = vec!["counters".to_string()];
    let c0 = cpu();
    let t0 = Instant::now();
    let hs: Vec<_> = (0..threads)
        .map(|t| {
            let (m, ns) = (m.clone(), ns.clone());
            std::thread::spawn(move || {
                let mut attempts = 0u64;
                for i in 0..each {
                    let key = format!("c{}", (t * each + i) % 16);
                    let (_, rep) = m
                        .state
                        .transact("bench", "bench", TxPolicy::default(), |tx| {
                            let cur = tx.get(&ns, &key)?;
                            let ver = cur.as_ref().map_or(0, |i| i.version);
                            let next =
                                apply_update(cur.map(|i| i.value), &[serde_json::json!({"op": "inc", "path": "/n", "by": 1})]).map_err(StateError::Invalid)?;
                            tx.put(&ns, &key, next, &Put { expected_version: Some(ver), ..Put::default() })
                        })
                        .unwrap();
                    attempts += u64::from(rep.attempts);
                }
                attempts
            })
        })
        .collect();
    let attempts: u64 = hs.into_iter().map(|h| h.join().unwrap()).sum();
    let n = (threads * each) as f64;
    println!(
        "counter, {threads} threads: cpu {:.1} us/op (all threads), {:.2} attempts per transaction, {:.0} ops/s, syncs {}",
        (cpu() - c0) * 1e6 / n,
        attempts as f64 / n,
        n / t0.elapsed().as_secs_f64(),
        m.state.syncs()
    );
    let _ = std::fs::remove_dir_all(&d);
}
