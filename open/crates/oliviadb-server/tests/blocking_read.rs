// SPDX-License-Identifier: Apache-2.0
//! A table read made on a worker of the multi-thread runtime (frames of the native protocol
//! are answered on the receiving task) must not hold the worker: with the server's wrapper
//! installed, as many reads are in flight as there are tasks, not as many as workers. The
//! expectation is the design's (nothing else runs on a worker blocked in a read), counted at
//! the file-system boundary, not timed.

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
fn reads_on_a_worker_do_not_hold_the_runtime() {
    oliviadb_server::wire::install_blocking_read();
    let g = Arc::new(Gauge::default());
    let vfs: Arc<dyn Vfs> = Arc::new(SlowVfs(g.clone()));
    let node = Node::new(1 << 20, 16, usize::MAX);
    let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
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
    let max = g.max.load(Ordering::SeqCst);
    assert!(max >= 6, "at most {max} reads were in flight on a runtime of 2 workers");
}

#[test]
fn reads_outside_a_runtime_and_on_a_current_thread_runtime_just_run() {
    oliviadb_server::wire::install_blocking_read();
    let g = Arc::new(Gauge::default());
    let vfs: Arc<dyn Vfs> = Arc::new(SlowVfs(g.clone()));
    let node = Node::new(1 << 20, 16, usize::MAX);
    let mut b = [1u8; 16];
    node.read(vfs.as_ref(), "t", 0, &mut b).unwrap();
    assert_eq!(b, [0u8; 16]);
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    rt.block_on(async {
        node.read(vfs.as_ref(), "t", 0, &mut b).unwrap();
    });
}
