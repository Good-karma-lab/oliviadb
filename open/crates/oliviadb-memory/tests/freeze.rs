// SPDX-License-Identifier: Apache-2.0
//! Agent memory under the write freeze: with every sync of its trees failing (injected by
//! the storage simulator), writes are refused with the retryable `Unavailable` (the
//! network API answers 503 with `retryable`), reads go on.

use oliviadb_core::clock::ManualClock;
use oliviadb_core::sim::{Faults, SimVfs};
use oliviadb_core::vfs::Vfs;
use oliviadb_core::{Db, Options};
use oliviadb_memory::*;
use std::sync::Arc;

fn rem(step: &str, text: &str) -> Remember {
    Remember {
        tenant: "acme".into(),
        principal: "agent-a".into(),
        thread: "t1".into(),
        step_id: step.into(),
        text: text.into(),
        at_ms: None,
        entities: vec![],
        claims: vec![],
        durability: Durability::Durable,
        visibility: Visibility::Tenant,
    }
}

#[test]
fn writes_are_refused_retryably_while_frozen() {
    let d = std::env::temp_dir().join(format!("oliviadb-mem-freeze-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let vfs = SimVfs::new(3);
    let v: Arc<dyn Vfs> = vfs.clone();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let node = oliviadb_core::Node::new(1 << 20, 64, usize::MAX);
    let opts = Options { node: Some(node.clone()), ..Options::default() };
    let durable = Db::open(v.clone(), "durable", opts.clone(), clock.clone()).unwrap();
    let session = Db::open(v, "session", opts, clock.clone()).unwrap();
    let mut c = Config::new(&d, oliviadb_testkit::key("master-7"));
    c.clock = clock;
    let m = Memory::open_with_trees(c, durable, session).unwrap();
    m.remember(&rem("s1", "Caroline works at Acme.")).unwrap();
    vfs.set_faults(Faults { sync_error: (1, 1), write_error: (1, 1), ..Faults::NONE });
    let first = m.remember(&rem("s2", "Caroline moved to Globex.")).unwrap_err();
    assert!(node.frozen().is_some(), "the node froze ({first})");
    let again = m.remember(&rem("s3", "Caroline likes hiking.")).unwrap_err();
    assert!(matches!(again, MemError::Unavailable(_)), "{again}");
    // Reads go on.
    vfs.set_faults(Faults::NONE);
    let r = m
        .recall(&Recall {
            tenant: "acme".into(),
            principal: "agent-a".into(),
            teams: vec![],
            thread: None,
            query: "Where does Caroline work?".into(),
            budget: 500,
            min_ts: None,
            known_at: None,
            valid_at: None,
            already: vec![],
            alternatives: false,
        })
        .unwrap();
    assert!(!r.items.is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// OliviaDB/oliviadb#157: the write whose log append fails (and freezes the node) is not applied:
/// it answers the retryable `Unavailable` like the writes after it, not an engine error the
/// network API shows as a 500 (agent state) or 422 (agent memory). A write whose sync fails may
/// be on disk: `Unconfirmed` (outcome unknown).
#[test]
fn the_write_that_triggers_the_freeze_is_retryable_not_an_engine_error() {
    let d = std::env::temp_dir().join(format!("oliviadb-mem-freeze-first-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let vfs = SimVfs::new(5);
    let v: Arc<dyn Vfs> = vfs.clone();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let node = oliviadb_core::Node::new(1 << 20, 64, usize::MAX);
    let opts = Options { node: Some(node.clone()), ..Options::default() };
    let durable = Db::open(v.clone(), "durable", opts.clone(), clock.clone()).unwrap();
    let session = Db::open(v.clone(), "session", opts.clone(), clock.clone()).unwrap();
    let state = Db::open(v, "state", opts, clock.clone()).unwrap();
    let mut c = Config::new(&d, oliviadb_testkit::key("master-8"));
    c.clock = clock;
    let m = Memory::open_with_state(c, durable, session, Some(state)).unwrap();
    m.remember(&rem("s1", "Caroline works at Acme.")).unwrap();
    // The log append fails: nothing was written.
    vfs.set_faults(Faults { write_error: (1, 1), ..Faults::NONE });
    let e = m.remember(&rem("s2", "Caroline moved to Globex.")).unwrap_err();
    assert!(matches!(e, MemError::Unavailable(_)), "{e}");
    assert!(e.to_string().contains("No space") || e.to_string().contains("i/o"), "the cause is in the message: {e}");
    assert!(node.frozen().is_some());
    // Agent state shares the node: its writes say the same.
    let e = m.state.put("acme", "a", &["ns".to_string()], "k", serde_json::json!({"n": 1}), &oliviadb_memory::state::Put::default()).unwrap_err();
    assert!(matches!(e, oliviadb_memory::state::StateError::Unavailable(_)), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

/// The first write of a tree whose log append fails, with nothing frozen before it (agent state).
#[test]
fn a_failed_log_append_of_agent_state_is_unavailable() {
    let d = std::env::temp_dir().join(format!("oliviadb-state-freeze-first-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    let vfs = SimVfs::new(6);
    let v: Arc<dyn Vfs> = vfs.clone();
    let clock = Arc::new(ManualClock::new(1_700_000_000_000));
    let node = oliviadb_core::Node::new(1 << 20, 64, usize::MAX);
    let opts = Options { node: Some(node.clone()), ..Options::default() };
    let durable = Db::open(v.clone(), "durable", opts.clone(), clock.clone()).unwrap();
    let session = Db::open(v.clone(), "session", opts.clone(), clock.clone()).unwrap();
    let state = Db::open(v, "state", opts, clock.clone()).unwrap();
    let mut c = Config::new(&d, oliviadb_testkit::key("master-8"));
    c.clock = clock;
    let m = Memory::open_with_state(c, durable, session, Some(state)).unwrap();
    vfs.set_faults(Faults { write_error: (1, 1), ..Faults::NONE });
    let e = m.state.put("acme", "a", &["ns".to_string()], "k", serde_json::json!({"n": 1}), &oliviadb_memory::state::Put::default()).unwrap_err();
    assert!(matches!(e, oliviadb_memory::state::StateError::Unavailable(_)), "{e}");
    assert!(node.frozen().is_some());
    let _ = std::fs::remove_dir_all(&d);
}
