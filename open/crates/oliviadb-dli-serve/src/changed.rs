// SPDX-License-Identifier: Apache-2.0
//! The wake-up of calls that wait for a change of the lock table.
//!
//! The system is held shared by retrieval calls, so a waiting call cannot sleep on a
//! condition variable of the system's own mutex. A call takes a [`Ticket`] (a count of
//! calls that may wait, and the number of changes seen so far) *before* its attempt, and, if
//! the attempt has to wait, sleeps only while that number has not moved. A change is
//! announced after it is made: with no ticket out the announcement costs one load, and
//! a call whose ticket came later than that load made its attempt after the change.
//! Only a call asleep makes the announcer take the gate and wake it.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Instant;

#[derive(Default)]
pub struct Changed {
    changes: AtomicU64,
    /// Tickets out.
    waiters: AtomicUsize,
    /// Calls asleep in [`Ticket::wait`].
    sleepers: AtomicUsize,
    gate: Mutex<()>,
    cv: Condvar,
}

/// A waiter's registration; it counts as a waiter until dropped.
pub struct Ticket<'a> {
    c: &'a Changed,
    seen: std::cell::Cell<u64>,
}

impl Changed {
    /// The lock table (or a program's cancellation) changed: wake the waiters.
    pub fn notify_all(&self) {
        if self.waiters.load(Ordering::SeqCst) == 0 {
            return;
        }
        self.notify_all_counted();
    }

    fn notify_all_counted(&self) {
        self.changes.fetch_add(1, Ordering::SeqCst);
        if self.sleepers.load(Ordering::SeqCst) == 0 {
            return;
        }
        // Taking the gate orders this with a sleeper that checked the count and is about to
        // sleep: it either sees the new count or is asleep when the notification comes.
        drop(self.gate.lock().unwrap_or_else(|e| e.into_inner()));
        self.cv.notify_all();
    }

    /// The call that holds `own` changed the lock table itself (its refused attempt gave up a
    /// positional lock): wake the others, and count the change as seen by `own`'s call, which
    /// has the lock table as it left it.
    pub fn notify_others(&self, own: Option<&Ticket<'_>>) {
        match own {
            None => self.notify_all(),
            Some(t) => {
                if self.waiters.load(Ordering::SeqCst) == 0 {
                    return;
                }
                t.seen.set(t.seen.get() + 1);
                self.notify_all_counted();
            }
        }
    }

    /// Register as a possible waiter; the attempt comes after this.
    pub fn ticket(&self) -> Ticket<'_> {
        self.waiters.fetch_add(1, Ordering::SeqCst);
        Ticket { c: self, seen: std::cell::Cell::new(self.changes.load(Ordering::SeqCst)) }
    }
}

impl Ticket<'_> {
    /// Sleep until a change after this ticket was taken, or `until`.
    pub fn wait(&self, until: Option<Instant>) {
        let mut g = self.c.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.c.sleepers.fetch_add(1, Ordering::SeqCst);
        while self.c.changes.load(Ordering::SeqCst) == self.seen.get() {
            match until {
                None => g = self.c.cv.wait(g).unwrap_or_else(|e| e.into_inner()),
                Some(d) => {
                    let now = Instant::now();
                    if now >= d {
                        break;
                    }
                    g = self.c.cv.wait_timeout(g, d - now).unwrap_or_else(|e| e.into_inner()).0;
                }
            }
        }
        self.c.sleepers.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        self.c.waiters.fetch_sub(1, Ordering::SeqCst);
    }
}
