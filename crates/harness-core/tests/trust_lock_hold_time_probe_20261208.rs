#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! PROBE (2026-12-08, measurement only): observes how long `trust::add_with_lock_timeout`
//! takes per call and where TimedOut results fall, under the same shape as
//! `trust_lock_starvation_red_20261207` (32 threads x 8 adds, 200 ms timeout).
//!
//! It asserts nothing about the lock; it only prints numbers. Part 1 measures a
//! single-threaded sequence of adds (no contention, so call time ~ lock hold time
//! plus a negligible uncontended acquire). Part 2 reproduces the contended shape and
//! reports per-call duration percentiles, timeout count, and the time distribution
//! (start offset from the barrier release) of the calls that timed out.
//!
//! Integration test => its own process; HOME is pinned to a temp dir.

use harness_core::trust;
use std::time::{Duration, Instant};

const THREADS: usize = 32;
const ADDS_PER_THREAD: usize = 8;
const LOCK_TIMEOUT: Duration = Duration::from_millis(200);

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx]
}

fn summarize(label: &str, mut ms: Vec<f64>) {
    ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    println!(
        "PROBE {label}: n={} min={:.1} p50={:.1} p90={:.1} p99={:.1} max={:.1} (ms)",
        ms.len(),
        ms[0],
        pct(&ms, 0.5),
        pct(&ms, 0.9),
        pct(&ms, 0.99),
        ms[ms.len() - 1]
    );
}

#[test]
#[ignore = "probe: measurement only"]
fn probe_hold_time_and_timeouts() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", home.path());
    std::env::remove_var("HARNESS_TRUST_ALL");

    // Part 1: single thread, no contention. Call time ~ hold time.
    let total = THREADS * ADDS_PER_THREAD;
    let seq_dirs: Vec<_> = (0..total).map(|_| tempfile::tempdir().unwrap()).collect();
    let mut seq_ms = Vec::new();
    for d in &seq_dirs {
        let t = Instant::now();
        trust::add_with_lock_timeout(d.path(), Duration::from_secs(10)).unwrap();
        seq_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    summarize("single-thread add (all)", seq_ms.clone());
    summarize("single-thread add (first 32)", seq_ms[..32].to_vec());
    summarize("single-thread add (last 32)", seq_ms[total - 32..].to_vec());
    let over200 = seq_ms.iter().filter(|m| **m > 200.0).count();
    println!("PROBE single-thread: calls_over_200ms={over200}");

    // Part 2: fresh HOME (empty trust list), contended.
    let home2 = tempfile::tempdir().unwrap();
    std::env::set_var("HOME", home2.path());
    let projs: Vec<Vec<tempfile::TempDir>> = (0..THREADS)
        .map(|_| {
            (0..ADDS_PER_THREAD)
                .map(|_| tempfile::tempdir().unwrap())
                .collect()
        })
        .collect();
    let barrier = std::sync::Barrier::new(THREADS);
    let t0 = std::sync::OnceLock::<Instant>::new();

    // (start offset ms, duration ms, ok)
    let rows: Vec<(f64, f64, bool)> = std::thread::scope(|s| {
        let hs: Vec<_> = projs
            .iter()
            .map(|mine| {
                let barrier = &barrier;
                let t0 = &t0;
                s.spawn(move || {
                    if barrier.wait().is_leader() {
                        let _ = t0.set(Instant::now());
                    }
                    barrier.wait();
                    let base = *t0.get().unwrap();
                    mine.iter()
                        .map(|p| {
                            let start = Instant::now();
                            let r = trust::add_with_lock_timeout(p.path(), LOCK_TIMEOUT);
                            (
                                start.duration_since(base).as_secs_f64() * 1000.0,
                                start.elapsed().as_secs_f64() * 1000.0,
                                r.is_ok(),
                            )
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });

    let wall = rows.iter().map(|r| r.0 + r.1).fold(0.0, f64::max);
    summarize("contended add (all)", rows.iter().map(|r| r.1).collect());
    let ok_ms: Vec<f64> = rows.iter().filter(|r| r.2).map(|r| r.1).collect();
    if !ok_ms.is_empty() {
        summarize("contended add (ok only)", ok_ms);
    }
    let timed_out: Vec<&(f64, f64, bool)> = rows.iter().filter(|r| !r.2).collect();
    println!(
        "PROBE contended: total={} timed_out={} wall_ms={:.0} ok_adds_per_s={:.1}",
        rows.len(),
        timed_out.len(),
        wall,
        (rows.len() - timed_out.len()) as f64 / (wall / 1000.0)
    );
    if !timed_out.is_empty() {
        let mut st: Vec<f64> = timed_out.iter().map(|r| r.0).collect();
        st.sort_by(|a, b| a.partial_cmp(b).unwrap());
        println!(
            "PROBE timed_out start offsets (ms since barrier): min={:.0} p50={:.0} max={:.0}",
            st[0],
            pct(&st, 0.5),
            st[st.len() - 1]
        );
    }
    // 1 s buckets by call END time; shows clustering of failures in time.
    let nb = (wall / 1000.0).ceil() as usize + 1;
    let mut hist = vec![(0usize, 0usize); nb];
    for r in &rows {
        let b = ((r.0 + r.1) / 1000.0) as usize;
        hist[b].0 += 1;
        if !r.2 {
            hist[b].1 += 1;
        }
    }
    let line: Vec<String> = hist
        .iter()
        .enumerate()
        .map(|(i, (n, f))| format!("{i}s:{n}calls/{f}fail"))
        .collect();
    println!("PROBE end-time histogram: {}", line.join(" "));
}
