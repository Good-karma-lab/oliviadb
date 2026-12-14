// SPDX-License-Identifier: Apache-2.0
//! Regression test for the "store is open in this process" reopen race in
//! `dsl_server::start_evolved`: `App::spawn_native_maintenance` runs maintenance on an OS thread
//! that upgrades `Weak<App>` to `Arc<App>`. If a caller drops the runtime and reopens the store
//! while a maintenance pass is in flight, reopening fails with `Error::InUse` unless maintenance is
//! stopped and joined before reopening.

mod dsl_server;

use oliviadb_server::native::maint::MAINT_HOOK;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

#[test]
fn start_evolved_reopen_waits_for_in_flight_maintenance() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let maint_done = Arc::new(AtomicBool::new(false));
    let maint_done_hook = maint_done.clone();

    *MAINT_HOOK.lock().unwrap() = Some(Box::new(move || {
        let _ = entered_tx.send(());
        let _ = release_rx.recv();
        maint_done_hook.store(true, Ordering::SeqCst);
    }));

    // Start the server with a 1 ms maintenance interval so the hook fires deterministically.
    let bank = dsl_server::serve_with("reopen-race", false, Duration::from_millis(1));
    let stop_sig = bank.maintenance_stop_signal();

    // Wait for observable state: the maintenance thread is now inside Native::maintain()
    // holding a strong Arc<App>.
    entered_rx.recv_timeout(Duration::from_secs(5)).expect("maintenance pass did not start");

    let (done_tx, done_rx) = mpsc::channel::<Result<(), String>>();
    let (wake_tx, wake_rx) = mpsc::channel::<()>();

    // Watcher thread: when shutdown signals maintenance to stop, notify the main thread so it can
    // release the maintenance hook without any fixed sleep.
    let watcher = stop_sig.map(|sig: Arc<(Mutex<bool>, Condvar)>| {
        let wake = wake_tx.clone();
        std::thread::spawn(move || {
            let guard = sig.0.lock().unwrap_or_else(|e| e.into_inner());
            drop(sig.1.wait_while(guard, |stopped| !*stopped));
            let _ = wake.send(());
        })
    });

    let reopener = std::thread::spawn(move || {
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let evolved = dsl_server::evolve(bank, &dsl_server::bank_next(), Duration::from_millis(1));
            drop(evolved);
        }))
        .map_err(|p| p.downcast_ref::<String>().cloned().or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "panic".into()));
        let _ = done_tx.send(res);
        let _ = wake_tx.send(());
    });

    // Wait until either shutdown signals maintenance to stop (fixed) or reopener finishes early
    // with an InUse panic (unfixed).
    let _ = wake_rx.recv_timeout(Duration::from_secs(5));
    let _ = release_tx.send(());

    let res = done_rx.recv_timeout(Duration::from_secs(5)).expect("reopener did not finish");
    let _ = reopener.join();
    if let Some(w) = watcher {
        let _ = w.join();
    }
    assert!(res.is_ok(), "reopen failed while maintenance was in flight: {}", res.unwrap_err());
    assert!(maint_done.load(Ordering::SeqCst), "reopen finished before in-flight maintenance exited");
}
