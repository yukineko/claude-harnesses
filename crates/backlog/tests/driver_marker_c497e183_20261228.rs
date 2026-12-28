// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog c497e183 R2: `backlog driver register` records a per-session marker
//! that survives registry reaping; `backlog driver unregister` removes it. The
//! marker is what lets `fde stop-gate` tell "reaped" from "never registered".
//!
//! ASSUMPTION (shared with the fde-side test): the marker is
//! `$HOME/.backlog/driver-markers/<fnv1a64-hex(session_id)>.marker`.
//!
//! DOES NOT PROVE: that `heartbeat` keeps or recreates the marker; that the
//! marker survives a reap of the `*.driver` record (only register/unregister are
//! driven here); per-project scoping of markers; fde's consumption of it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn home(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "backlog-c497-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d.canonicalize().unwrap()
}

fn run(home: &Path, args: &[&str]) -> i32 {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_backlog")))
        .args(args)
        .env("HOME", home)
        .current_dir(home)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap()
        .code()
        .unwrap_or(-1)
}

fn marker(home: &Path, sid: &str) -> PathBuf {
    let slug = format!("{:016x}", harness_core::hash::fnv1a64(sid.as_bytes()));
    home.join(".backlog")
        .join("driver-markers")
        .join(format!("{slug}.marker"))
}

const SID: &str = "sess-c497e183-0001";

#[test]
fn register_records_a_session_marker() {
    let h = home("reg");
    let proj = h.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let p = proj.to_str().unwrap();
    assert_eq!(
        run(
            &h,
            &["driver", "register", "--session-id", SID, "--project", p]
        ),
        0
    );
    assert!(
        marker(&h, SID).exists(),
        "marker missing: {}",
        marker(&h, SID).display()
    );
}

#[test]
fn unregister_removes_the_session_marker() {
    let h = home("unreg");
    let proj = h.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let p = proj.to_str().unwrap();
    assert_eq!(
        run(
            &h,
            &["driver", "register", "--session-id", SID, "--project", p]
        ),
        0
    );
    // Seed the marker so this test is RED/GREEN on unregister alone, not
    // vacuously green while register records nothing.
    let m = marker(&h, SID);
    std::fs::create_dir_all(m.parent().unwrap()).unwrap();
    std::fs::write(&m, "{}").unwrap();
    assert_eq!(
        run(
            &h,
            &["driver", "unregister", "--session-id", SID, "--project", p]
        ),
        0
    );
    assert!(
        !marker(&h, SID).exists(),
        "marker must be removed by unregister"
    );
}

#[test]
fn unregistered_never_registered_session_has_no_marker() {
    let h = home("never");
    let proj = h.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let p = proj.to_str().unwrap();
    assert_eq!(
        run(
            &h,
            &["driver", "unregister", "--session-id", SID, "--project", p]
        ),
        0
    );
    assert!(!marker(&h, SID).exists());
}
