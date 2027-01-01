// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 4ac2de0d: a chained `fde begin` naming an unratified target is
//! denied with "ratify it first", although the same `fde begin` run alone is
//! allowed. The reason must say the call has to run on its own.
//!
//! Does not prove: the exact wording (any of `alone` / `standalone` / `単独`).

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, pretooluse_payload, show, Engagement, TempPlace};
use serde_json::{json, Value};

fn gate(e: &Engagement, cwd: &Path, command: &str) -> Output {
    let home = TempPlace::new("fde-home-");
    let payload = pretooluse_payload(cwd, "Bash", json!({"command": command}));
    let mut child = Command::new(fde_bin())
        .current_dir(cwd)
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
    child.wait_with_output().expect("wait fde gate")
}

#[test]
#[ignore = "backlog RED: the deny reason for a chained fde begin does not say to run it alone"]
fn chained_begin_reason_says_run_it_alone() {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let outside = TempPlace::new("fde-outside-");
    let begin = format!("fde begin --spec {} {}", e.spec_str(), e.root().display());

    let alone = gate(&e, &outside.path, &begin);
    assert_eq!(
        code(&alone),
        Some(0),
        "fixture: alone passes: {}",
        show(&alone)
    );

    let out = gate(&e, &outside.path, &format!("true && {begin}"));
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
