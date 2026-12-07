#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-07): `TrustLock::acquire` polls `flock(LOCK_EX|LOCK_NB)` every
//! 5 ms until a fixed timeout. The wait is not fair (no queue), so under
//! contention a waiter can be barged past by later arrivals until it exceeds
//! the timeout, even though every holder only keeps the lock for one short
//! read-modify-write. `trust_add_failclosed::concurrent_adds_keep_every_entry`
//! (16 threads, 10 s) has been seen failing with "all 16 adds must succeed"
//! under machine load.
//!
//! This test shrinks the timeout through the `add_with_lock_timeout` seam so
//! the starvation is reproducible without a 10 s wait. The only failure we
//! count is a `TimedOut` caused purely by queueing: no holder is stuck, each
//! one finishes its add and releases the lock.
//!
//! Integration test => its own process; HOME is pinned to a temp dir.

use harness_core::trust;
use std::time::Duration;

const THREADS: usize = 32;
const ADDS_PER_THREAD: usize = 8;
const LOCK_TIMEOUT: Duration = Duration::from_millis(200);

#[test]
#[ignore = "RED(a7f02504): TrustLock polls flock unfairly; queue-only waiters exceed the lock timeout under contention)"]
fn queue_wait_alone_never_times_out_an_add() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", home.path());
    std::env::remove_var("HARNESS_TRUST_ALL");

    let projs: Vec<Vec<tempfile::TempDir>> = (0..THREADS)
        .map(|_| {
            (0..ADDS_PER_THREAD)
                .map(|_| tempfile::tempdir().unwrap())
                .collect()
        })
        .collect();
    let barrier = std::sync::Barrier::new(THREADS);

    let results: Vec<std::io::Result<std::path::PathBuf>> = std::thread::scope(|s| {
        let hs: Vec<_> = projs
            .iter()
            .map(|mine| {
                let barrier = &barrier;
                s.spawn(move || {
                    barrier.wait();
                    mine.iter()
                        .map(|p| trust::add_with_lock_timeout(p.path(), LOCK_TIMEOUT))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });

    let total = THREADS * ADDS_PER_THREAD;
    let failed: Vec<_> = results.iter().filter(|r| r.is_err()).collect();
    assert_eq!(
        failed.len(),
        0,
        "no holder is stuck (each add is one short read-modify-write), so queueing alone \
         must not fail an add: {} of {total} adds failed, e.g. {:?}",
        failed.len(),
        failed.first()
    );
}
