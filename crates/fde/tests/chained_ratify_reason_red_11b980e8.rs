// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 11b980e8: a chained `fde ratify --delegated --verdict` on an
//! unratified target is rightly denied, but the reason recommends the very
//! command just refused. It must say the call has to run on its own.
//!
//! Does not prove: the exact wording (any of `alone` / `standalone` / `単独`).

mod common;

use std::io::Write;
use std::process::{Command, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

#[test]
#[ignore = "backlog RED: the deny reason for a chained delegated ratify does not say to run it alone"]
fn chained_delegated_ratify_reason_says_run_it_alone() {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let outside = TempPlace::new("fde-outside-");
    let home = TempPlace::new("fde-home-");
    let command = format!(
        "cd {} && fde ratify --delegated --verdict /tmp/verdict.json",
        e.root().display()
    );
    let payload = pretooluse_payload(&outside.path, "Bash", json!({"command": command}));
    let mut child = Command::new(fde_bin())
        .current_dir(&outside.path)
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", &home.path)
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
    assert_eq!(code(&out), Some(2), "fixture: denied: {}", show(&out));
    let v: Value = serde_json::from_slice(&out.stdout).expect("gate JSON");
    let reason = v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .expect("deny reason");
    assert!(
        reason.contains("is not ratified"),
        "fixture: ratification deny: {reason}"
    );
    assert!(
        ["alone", "standalone", "単独"]
            .iter()
            .any(|w| reason.contains(w)),
        "reason must say the call has to run on its own: {reason}"
    );
}
