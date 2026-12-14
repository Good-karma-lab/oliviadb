// SPDX-License-Identifier: Apache-2.0
//! Key groups: one logical namespace stored in several physical ones.
//!
//! A group route tells a tree that the keys under a two-byte namespace belong to
//! several groups (data set groups of a DL/I database): `classify` names the group of a
//! logical key, group 0 stays under the namespace itself (clustered) and group `g` is stored
//! under `group_ns[g-1]` with the rest of the key unchanged. Callers see logical keys
//! only: reads, writes and cursors map them, and a cursor merges the groups back into
//! key order, so a walk over every key sees the same sequence with or without groups.
//! A cursor can be restricted to some groups ([`crate::DbIter::restrict_groups`]); the
//! other groups' blocks are then not read.
//! The log, the tables and replication carry physical keys.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// The group of a logical key (0: clustered).
pub type Classify = dyn Fn(&[u8]) -> u8 + Send + Sync;

pub struct GroupRoute {
    classify: Arc<Classify>,
    /// Physical namespace of group `g` (g >= 1) at index `g - 1`.
    group_ns: Vec<u16>,
}

impl GroupRoute {
    pub fn new(classify: Arc<Classify>, group_ns: Vec<u16>) -> GroupRoute {
        GroupRoute { classify, group_ns }
    }

    /// Number of groups, the clustered one included.
    pub fn groups(&self) -> usize {
        self.group_ns.len() + 1
    }

    pub fn group_ns(&self, g: usize) -> Option<u16> {
        g.checked_sub(1).and_then(|i| self.group_ns.get(i)).copied()
    }

    pub fn group_of(&self, key: &[u8]) -> usize {
        ((self.classify)(key) as usize).min(self.group_ns.len())
    }

    /// The physical key of a logical key (`None`: unchanged).
    pub fn phys(&self, key: &[u8]) -> Option<Vec<u8>> {
        let g = self.group_of(key);
        let ns = self.group_ns(g)?;
        let mut k = Vec::with_capacity(key.len());
        k.extend_from_slice(&ns.to_be_bytes());
        k.extend_from_slice(&key[2..]);
        Some(k)
    }
}

/// The routes of a tree, by logical namespace.
#[derive(Default)]
pub struct Routes {
    any: AtomicBool,
    map: RwLock<HashMap<u16, Arc<GroupRoute>>>,
}

impl Routes {
    pub fn any(&self) -> bool {
        self.any.load(Ordering::Relaxed)
    }

    pub fn set(&self, ns: u16, r: Arc<GroupRoute>) {
        self.map.write().unwrap_or_else(|e| e.into_inner()).insert(ns, r);
        self.any.store(true, Ordering::Relaxed);
    }

    pub fn get(&self, ns: u16) -> Option<Arc<GroupRoute>> {
        if !self.any() {
            return None;
        }
        self.map.read().unwrap_or_else(|e| e.into_inner()).get(&ns).cloned()
    }

    /// The route of the namespace of `key`.
    pub fn of_key(&self, key: &[u8]) -> Option<Arc<GroupRoute>> {
        if key.len() < 2 { None } else { self.get(u16::from_be_bytes([key[0], key[1]])) }
    }
}
