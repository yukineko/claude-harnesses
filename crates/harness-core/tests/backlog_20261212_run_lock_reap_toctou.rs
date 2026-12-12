#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (p2, 2026-12-12): `run_lock::acquire_with_probe` reaps a dead
//! holder with an unconditional `remove_file(&path)` AFTER the liveness probe
//! (run_lock.rs, the `if holder_gone { let _ = std::fs::remove_file(&path);`
//! arm). Between "read the dead holder's info" and that `remove_file`, a second
//! waiter can reap the same dead lock and publish ITS OWN fresh lock; the first
//! waiter then deletes the fresh live lock and takes it as well -> two holders.
//!
//! The interposed `kill` models the second waiter: when the first waiter probes
//! the dead pid, `kill` swaps the lock file for a live holder's lock (this
//! process's pid, run_id "other-waiter") and then answers "dead".
//! Expected: the first waiter must NOT take a lock that a live holder now owns
//! (Contended, other holder's body intact). Actual: Ok(guard).

use harness_core::run_lock::{acquire_with_probe, AcquireError, LIVENESS_PROBE_INTERVAL};
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

#[test]
#[ignore = "RED(34bd687e): reap deletes a lock another waiter republished"]
fn reap_must_not_delete_a_lock_republished_by_another_waiter() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("run-1.lock");

    // A dead holder (a reaped child's pid).
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    std::fs::write(
        &p,
        format!(r#"{{"pid":{dead},"run_id":"run-1","acquired_at":0}}"#),
    )
    .unwrap();

    // The live holder that appears mid-probe: this very process.
    let live = format!(
        r#"{{"pid":{},"run_id":"other-waiter","acquired_at":1}}"#,
        std::process::id()
    );
    let bin = t.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let kill = bin.join("kill");
    std::fs::write(
        &kill,
        format!(
            "#!/bin/sh\nprintf '%s' '{live}' > '{}'\nexit 1\n",
            p.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&kill, std::fs::Permissions::from_mode(0o755)).unwrap();

    let res = acquire_with_probe(
        p.clone(),
        Duration::from_millis(300),
        Some(bin.as_os_str()),
        LIVENESS_PROBE_INTERVAL,
    );
    let body = std::fs::read_to_string(&p).unwrap_or_default();
    assert!(
        matches!(res, Err(AcquireError::Contended { .. })),
        "waiter stole a live holder's freshly published lock (reap TOCTOU): {res:?}"
    );
    assert!(
        body.contains("other-waiter"),
        "other holder's lock destroyed: {body}"
    );
}
