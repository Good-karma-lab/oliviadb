// SPDX-License-Identifier: Apache-2.0
//! Graceful shutdown (OliviaDB/oliviadb#173, `docs/operations.md`): on SIGTERM or SIGINT the
//! server stops taking new requests (HTTP 503 `shutting-down`, `retryable: true` with
//! `Retry-After`, the native protocol's ERROR 503 the same; `/readyz` 503 so that a balancer stops
//! sending), lets the requests in flight finish for up to `shutdown_grace_ms` (default 30 s), and
//! then exits with 128 plus the signal number.
//!
//! A refused request was **not done** (it is refused before it starts), so a client may send it
//! again, to this node when it is back or to another: that is what `retryable: true` means
//! (`docs/network-api.md`, Errors). A request that has started is never cut halfway: the
//! deadline ends the wait for reads, streams and idle work, but a request that may write
//! (every method but GET) is waited for however long it takes, because the commit it is in
//! is either done or not, and a process that exits in the middle of it leaves the client with an
//! outcome it cannot know. Such a request is bounded by the store's own lock and sync timeouts;
//! a supervisor's SIGKILL is the last resort and is as safe as a crash (the log recovers).

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct State {
    draining: bool,
    /// Requests that started and may still read or write.
    active: usize,
    /// Of those, the ones that may write.
    writers: usize,
}

/// Counts the requests in work and refuses new ones once draining has begun.
#[derive(Default)]
pub struct Drain {
    state: Mutex<State>,
    changed: Condvar,
}

/// A request in work; the drain waits for it until it is dropped.
#[must_use = "the request is in work while this is held"]
pub struct Active<'a> {
    drain: &'a Drain,
    writes: bool,
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        self.drain.leave(self.writes);
    }
}

/// A request in work that owns its share of the drain, for the facades whose requests outlive a
/// borrow (a SQL session's thread, a Redis-protocol connection's task): the same as [`Active`].
#[must_use = "the request is in work while this is held"]
pub struct Held {
    drain: Arc<Drain>,
    writes: bool,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.drain.leave(self.writes);
    }
}

impl Drain {
    /// A request starts: `None` once draining has begun (it is refused and not started).
    /// `writes`: it may write, so the drain waits for it past the deadline.
    pub fn enter(&self, writes: bool) -> Option<Active<'_>> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.draining {
            return None;
        }
        s.active += 1;
        if writes {
            s.writers += 1;
        }
        Some(Active { drain: self, writes })
    }

    /// As [`Drain::enter`], for a holder that does not borrow the drain.
    pub fn enter_owned(self: &Arc<Self>, writes: bool) -> Option<Held> {
        let a = self.enter(writes)?;
        std::mem::forget(a);
        Some(Held { drain: self.clone(), writes })
    }

    fn leave(&self, writes: bool) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.active -= 1;
        if writes {
            s.writers -= 1;
        }
        self.changed.notify_all();
    }

    /// Whether new requests are being refused.
    pub fn draining(&self) -> bool {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).draining
    }

    /// New requests are refused from now on.
    pub fn begin(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).draining = true;
    }

    /// Requests in work: all, and those that may write.
    pub fn counts(&self) -> (usize, usize) {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (s.active, s.writers)
    }

    /// Blocks until no request is in work, or until `grace` has passed and none that may
    /// write is in work. Returns how many requests were still in work when it returned (they
    /// are reads that the deadline cuts); `log` is called about once a second while a write is
    /// waited for past the deadline.
    pub fn wait(&self, grace: Duration, mut log: impl FnMut(usize, usize)) -> usize {
        let deadline = Instant::now() + grace;
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let now = Instant::now();
            if s.active == 0 {
                return 0;
            }
            if now >= deadline {
                if s.writers == 0 {
                    return s.active;
                }
                log(s.active, s.writers);
                let (g, _) = self.changed.wait_timeout(s, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner());
                s = g;
            } else {
                let (g, _) = self.changed.wait_timeout(s, deadline - now).unwrap_or_else(|e| e.into_inner());
                s = g;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_requests_are_refused_once_draining_and_the_wait_ends_when_they_finish() {
        let d = Arc::new(Drain::default());
        let a = d.enter(false).expect("not draining yet");
        let w = d.enter(true).expect("not draining yet");
        d.begin();
        assert!(d.enter(false).is_none() && d.enter(true).is_none(), "refused, not started");
        assert_eq!(d.counts(), (2, 1));
        let d2 = d.clone();
        let t = std::thread::spawn(move || d2.wait(Duration::from_secs(30), |_, _| {}));
        std::thread::sleep(Duration::from_millis(50));
        drop(a);
        drop(w);
        assert_eq!(t.join().unwrap(), 0);
    }

    #[test]
    fn the_deadline_cuts_reads_but_a_write_is_waited_for() {
        let d = Arc::new(Drain::default());
        let read = d.enter(false).unwrap();
        let write = d.enter(true).unwrap();
        d.begin();
        let d2 = d.clone();
        let t = std::thread::spawn(move || {
            let mut logged = 0;
            let left = d2.wait(Duration::from_millis(100), |_, w| {
                assert_eq!(w, 1);
                logged += 1;
            });
            (left, logged)
        });
        // Past the deadline, with the write still running: the wait has not returned.
        std::thread::sleep(Duration::from_millis(400));
        assert!(!t.is_finished(), "a write in work is waited for past the deadline");
        drop(write);
        let (left, logged) = t.join().unwrap();
        assert_eq!(left, 1, "the read the deadline cut");
        assert!(logged >= 1);
        drop(read);
    }

    #[test]
    fn reads_alone_end_the_wait_at_the_deadline() {
        let d = Drain::default();
        let _read = d.enter(false).unwrap();
        d.begin();
        let t0 = Instant::now();
        assert_eq!(d.wait(Duration::from_millis(100), |_, _| {}), 1);
        assert!(t0.elapsed() < Duration::from_secs(5));
    }
}
