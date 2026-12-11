#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Contract tests: the day-file append lock is bounded (~500 ms), never an
//! indefinite wait. Written by an independent test writer (CLAUDE.md §2(a))
//! against the documented contract of `usage_log::record_in`.

use std::os::unix::io::AsRawFd;
use std::time::{Duration, Instant};

use chrono::{TimeZone, Utc};
use harness_core::usage_log::{
    day_file, record_in, write_failures_in, Event, Kind, Outcome, Token, UsageError,
};

fn event() -> Event {
    Event {
        kind: Kind::Gate,
        name: Token::new("lockgate").unwrap(),
        sub: None,
        outcome: Outcome::Allow,
        session: None,
        rule: None,
    }
}

#[test]
fn held_exclusive_flock_makes_record_in_fail_within_bound_and_unlock_recovers() {
    let tmp = tempfile::tempdir().unwrap();
    let now = Utc.with_ymd_and_hms(2026, 12, 7, 12, 30, 0).unwrap();
    let file = day_file(tmp.path(), now);

    // Hold LOCK_EX on the day file through a separate handle.
    let holder = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .unwrap();
    let rc = unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX) };
    assert_eq!(rc, 0, "test setup: could not take LOCK_EX");
    let size_before = std::fs::metadata(&file).unwrap().len();
    assert_eq!(write_failures_in(tmp.path()).unwrap(), 0);

    // 1. Bounded failure while the lock is held.
    let mut diag: Vec<u8> = Vec::new();
    let t0 = Instant::now();
    let r = record_in(tmp.path(), &event(), now, &mut diag);
    let elapsed = t0.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "record_in must return within 2s under a held lock, took {elapsed:?}"
    );
    assert!(
        matches!(r, Err(UsageError::Write { .. })),
        "expected Err(UsageError::Write), got {r:?}"
    );
    assert_eq!(
        write_failures_in(tmp.path()).unwrap(),
        1,
        "write-failures must go 0 -> 1"
    );
    assert_eq!(
        std::fs::metadata(&file).unwrap().len(),
        size_before,
        "day file must not be appended to while locked"
    );

    // 2. After release, the write succeeds with one appended line.
    let rc = unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_UN) };
    assert_eq!(rc, 0, "test setup: could not release lock");
    let r2 = record_in(tmp.path(), &event(), now, &mut diag);
    assert!(r2.is_ok(), "record_in after unlock must be Ok, got {r2:?}");
    let content = std::fs::read_to_string(&file).unwrap();
    assert_eq!(
        content.lines().count(),
        1,
        "exactly one line, got {content:?}"
    );
}
