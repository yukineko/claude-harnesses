// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(target_os = "macos")]
//! backlog b856009c: a CMD that passes outside fde and fails only because the
//! `sandbox-exec` profile refuses its write must not be recorded as RED.
//! The assertion does not prescribe how the denial is detected.
//!
//! Does not prove: denials whose failure the CMD swallows or rewords, or
//! non-write denials.

mod common;

use std::fs;
use std::process::Command;

use common::{code, show, snapshot_files, Engagement, TempPlace};

#[test]
#[ignore = "backlog RED: a sandbox-exec write denial is recorded as RED on macOS"]
fn cmd_failing_only_on_sandbox_denial_is_not_recorded_as_red() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let outside = TempPlace::new("fde-outside-allow-set-");
    let probe = outside.path.join("probe");
    let cmd = format!("echo x > '{}'", probe.display());

    let raw = Command::new("sh")
        .args(["-c", &cmd])
        .current_dir(e.root())
        .output()
        .expect("spawn sh");
    assert_eq!(
        code(&raw),
        Some(0),
        "fixture: passes unconfined: {}",
        show(&raw)
    );
    fs::remove_file(&probe).unwrap();

    let before = snapshot_files(&e.state.path);
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    let changed = before != snapshot_files(&e.state.path);
    assert!(!probe.exists(), "fixture: the sandbox refused the write");
    assert_eq!(
        code(&out),
        Some(2),
        "sandbox denial must be undetermined: state dir changed={changed}: {}",
        show(&out)
    );
    assert!(!changed, "nothing may be recorded: {}", show(&out));
}
