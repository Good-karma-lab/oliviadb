// SPDX-License-Identifier: Apache-2.0
//! With `set_inline_reads(limit)` at most `limit` table reads run on the workers that make
//! them; the others are handed off with `block_in_place`, so the runtime keeps serving and
//! as many reads are in flight as there are tasks. The expectation is the design's, counted at
//! the file-system boundary and in `wire::read_counts`, not timed. Its own test binary: the
//! setting is process-wide.

use oliviadb_core::Node;
use oliviadb_core::error::Result;
use oliviadb_core::vfs::{StoreLock, VFile, Vfs};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

#[derive(Default)]
struct Gauge {
    now: AtomicUsize,
    max: AtomicUsize,
}

struct Slow(Arc<Gauge>);
impl VFile for Slow {
    fn len(&self) -> Result<u64> {
        Ok(1 << 20)
    }
    fn read_at(&self, _off: u64, buf: &mut [u8]) -> Result<()> {
        let n = self.0.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.max.fetch_max(n, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(150));
        self.0.now.fetch_sub(1, Ordering::SeqCst);
        buf.fill(0);
        Ok(())
    }
    fn append(&mut self, _: &[u8]) -> Result<()> {
        unreachable!()
    }
    fn sync(&mut self) -> Result<()> {
        unreachable!()
    }
    fn truncate(&mut self, _: u64) -> Result<()> {
        unreachable!()
    }
}

struct SlowVfs(Arc<Gauge>);
impl Vfs for SlowVfs {
    fn create(&self, _: &str) -> Result<Box<dyn VFile>> {
        unreachable!()
    }
    fn open(&self, _: &str) -> Result<Box<dyn VFile>> {
        Ok(Box::new(Slow(self.0.clone())))
    }
    fn exists(&self, _: &str) -> bool {
        true
    }
    fn remove(&self, _: &str) -> Result<()> {
        unreachable!()
    }
    fn rename(&self, _: &str, _: &str) -> Result<()> {
        unreachable!()
    }
    fn list(&self, _: &str) -> Result<Vec<String>> {
        unreachable!()
    }
    fn mkdir_all(&self, _: &str) -> Result<()> {
        unreachable!()
    }
    fn sync_dir(&self, _: &str) -> Result<()> {
        unreachable!()
    }
    fn lock_store(&self, _: &str) -> Result<StoreLock> {
        Ok(StoreLock::none())
    }
}

#[test]
fn reads_up_to_the_limit_run_in_place_and_the_rest_are_handed_off() {
    oliviadb_server::wire::install_blocking_read();
    oliviadb_server::wire::set_inline_reads(2);
    let g = Arc::new(Gauge::default());
    let vfs: Arc<dyn Vfs> = Arc::new(SlowVfs(g.clone()));
    let node = Node::new(1 << 20, 16, usize::MAX);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build().unwrap();
    rt.block_on(async {
        let tasks: Vec<_> = (0..8)
            .map(|i| {
                let (node, vfs) = (node.clone(), vfs.clone());
                tokio::spawn(async move {
                    let mut b = [0u8; 16];
                    node.read(vfs.as_ref(), "t", i * 16, &mut b).unwrap();
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
    });
    let (inline, handed) = oliviadb_server::wire::read_counts();
    assert_eq!(inline + handed, 8, "every read is counted once");
    assert!(inline >= 1, "some reads ran in place");
    assert!(handed >= 6, "at most 2 at a time run in place: {handed} were handed off");
    let max = g.max.load(Ordering::SeqCst);
    assert!(max >= 6, "at most {max} reads were in flight on a runtime of 4 workers");
}
