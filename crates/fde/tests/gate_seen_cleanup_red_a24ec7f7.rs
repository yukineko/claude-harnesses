// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog a24ec7f7 (decision fde-decide-561caeada57f): when `fde gate` writes
//! its marker, it deletes the legacy `gate-seen.json` and per-session markers
//! older than 30 days; recent markers stay.
//!
//! Does not prove: the exact 30-day boundary, or cleanup failure handling.

mod common;

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::json;

const DAY: u64 = 24 * 60 * 60;

fn put_marker(path: &Path, age_days: u64) {
    let then = SystemTime::now() - Duration::from_secs(age_days * DAY);
    let seen_at = then.duration_since(UNIX_EPOCH).unwrap().as_secs();
    fs::write(
        path,
        format!("{{\"version\":\"0.1.1\",\"seen_at\":{seen_at}}}"),
    )
    .unwrap();
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
}

#[test]
#[ignore = "backlog RED: writing a gate marker never removes stale markers or the legacy gate-seen.json"]
fn writing_a_marker_removes_stale_and_legacy_markers() {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let markers = e.state.path.join("gate-seen");
    fs::create_dir_all(&markers).unwrap();
    let stale = markers.join("stale-session.json");
    let recent = markers.join("recent-session.json");
    let legacy = e.state.path.join("gate-seen.json");
    put_marker(&stale, 40);
    put_marker(&recent, 1);
    put_marker(&legacy, 40);

    let home = TempPlace::new("fde-home-");
    let payload = pretooluse_payload(e.root(), "Bash", json!({"command": "ls"}));
    let mut child = Command::new(fde_bin())
        .current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", &home.path)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde gate");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait fde gate");
    assert_eq!(code(&out), Some(0), "fixture gate: {}", show(&out));

    let written = fs::read_dir(&markers)
        .unwrap()
        .map(|d| d.unwrap().path())
        .filter(|p| p != &stale && p != &recent)
        .count();
    assert_eq!(
        written,
        1,
        "fixture: the gate wrote its own marker: {}",
        show(&out)
    );
    assert!(recent.exists(), "a 1-day-old marker must stay");
    assert!(!stale.exists(), "a 40-day-old marker must be deleted");
    assert!(
        !legacy.exists(),
        "the legacy gate-seen.json must be deleted"
    );
}
