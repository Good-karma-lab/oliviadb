// SPDX-License-Identifier: Apache-2.0
//! Locks that survive a panic. A `std` lock is poisoned when a thread panics while it holds the
//! guard, and every later `.lock().unwrap()` then panics too: one panic in a request would
//! turn into a failure of everything that shares the lock. These methods take the guard of a
//! poisoned lock (as `parking_lot` locks behave: they are never poisoned). Use them for state
//! whose every update leaves it valid, such as maps and counters; a lock that guards an
//! invariant across several steps must still be written so that a panic cannot leave it half done.

use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// [`Mutex::lock`] that ignores poisoning.
pub trait MutexExt<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T>;
}

impl<T> MutexExt<T> for Mutex<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// [`RwLock::read`] and [`RwLock::write`] that ignore poisoning.
pub trait RwLockExt<T> {
    fn read_ok(&self) -> RwLockReadGuard<'_, T>;
    fn write_ok(&self) -> RwLockWriteGuard<'_, T>;
}

impl<T> RwLockExt<T> for RwLock<T> {
    fn read_ok(&self) -> RwLockReadGuard<'_, T> {
        self.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write_ok(&self) -> RwLockWriteGuard<'_, T> {
        self.write().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_panic_with_the_lock_held_does_not_poison_later_users() {
        let m = Arc::new(Mutex::new(1));
        let r = Arc::new(RwLock::new(1));
        let (m2, r2) = (m.clone(), r.clone());
        let _ = std::thread::spawn(move || {
            let _a = m2.lock().unwrap();
            let _b = r2.write().unwrap();
            panic!("in a request");
        })
        .join();
        assert!(m.lock().is_err() && r.read().is_err(), "the std locks are poisoned");
        assert_eq!(*m.lock_ok(), 1);
        *r.write_ok() += 1;
        assert_eq!(*r.read_ok(), 2);
    }
}
