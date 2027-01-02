// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog a354b514: with the cwd inside an unratified target, the read-only
//! `sleep N; ls <file outside the target>` is denied by `fde gate` although it
//! names nothing in the target and writes nothing.
//! Does not prove: other `sleep` chains, or reads that name the target.

mod common;

use common::{code, pretooluse_payload, Engagement, TempPlace};
use serde_json::{json, Value};

fn decision(e: &Engagement, home: &TempPlace, cmd: &str) -> (Option<String>, String) {
    let payload = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let mut child = std::process::Command::new(common::fde_bin())
        .current_dir(e.root())
        .arg("gate")
        .env("FDE_STATE_DIR", &e.state.path)
        .env("HOME", &home.path)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("fde gate spawns");
    std::io::Write::write_all(
        &mut child.stdin.take().unwrap(),
        payload.to_string().as_bytes(),
    )
    .unwrap();
    let out = child.wait_with_output().expect("fde gate runs");
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let d = serde_json::from_str::<Value>(text.trim())
        .ok()
        .and_then(|v| {
            v["hookSpecificOutput"]["permissionDecision"]
                .as_str()
                .map(str::to_owned)
        });
    (d, text)
}

#[test]
#[ignore = "backlog RED: fde gate denies read-only `sleep 1; ls <outside file>` inside a target"]
fn sleep_then_ls_outside_the_target_is_not_denied() {
    let e = Engagement::new(&[("R1", "the fixture does one thing")]);
    e.begin();
    assert_eq!(code(&e.fde(&["status"])), Some(1), "fixture: unratified");
    let home = TempPlace::new("fde-home-");
    let outside = TempPlace::new("fde-outside-");
    let file = outside.path.join("log.txt");
    std::fs::write(&file, "x\n").unwrap();

    let cmd = format!("sleep 1; ls {}", file.display());
    let (d, out) = decision(&e, &home, &cmd);
    assert_ne!(d.as_deref(), Some("deny"), "`{cmd}` was denied: {out}");
}
