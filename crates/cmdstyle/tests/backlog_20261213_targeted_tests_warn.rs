#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (memory audit 2026-12-13, rule targeted-tests-not-full-suite; user
//! ruling 2026-11-07, test-strategy ruling 2026-12-06): a whole-workspace
//! `cargo test` (`--workspace` / `--all`, or no `-p`/`--package`) is nightly
//! only; per change run the targeted tests once. Observed at HEAD: nothing
//! warns — cmdstyle has no PreToolUse hook and no rule anywhere matches
//! `cargo test --workspace`.
//!
//! Desired (interface chosen by this test, the owner may rename it): a
//! `cmdstyle pre-tool-use` subcommand reads a PreToolUse:Bash payload and, for
//! a whole-workspace `cargo test`, prints hookSpecificOutput.additionalContext
//! that mentions `-p`. It never blocks (exit 0, no permissionDecision).
//! CONTROL (passes today, trivially, and must keep passing): `cargo test -p x
//! --test y` yields no additionalContext.
//!
//! DOES NOT PROVE: commands wrapped in `bash -c`, `xargs`, shell functions;
//! the exact wording of the warning; `cargo nextest`.

use std::io::Write;
use std::process::{Command, Stdio};

fn run(command: &str) -> (i32, String) {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_cmdstyle"))
        .arg("pre-tool-use")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cmdstyle");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.as_bytes())
        .expect("write stdin");
    let o = child.wait_with_output().expect("wait");
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).into_owned(),
    )
}

fn context(stdout: &str) -> Option<String> {
    let t = stdout.trim();
    if t.is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .map(str::to_string)
}

#[test]
fn control_targeted_cargo_test_gets_no_warning() {
    let (_code, out) = run("cargo test -p blastguard --test some_red_test");
    assert!(context(&out).is_none(), "targeted test must not warn: {out}");
}

#[test]
#[ignore = "RED(59d336b8): whole-workspace cargo test must get an advisory warning"]
fn whole_workspace_cargo_test_is_warned_not_blocked() {
    for cmd in [
        "cargo test --workspace",
        "cargo test --all",
        "cargo test",
        "cd /tmp && cargo test --workspace --no-fail-fast",
    ] {
        let (code, out) = run(cmd);
        assert_eq!(code, 0, "{cmd}: a warning never blocks: {out}");
        let ctx = context(&out).unwrap_or_else(|| panic!("{cmd}: no additionalContext: {out}"));
        assert!(ctx.contains("-p"), "{cmd}: warning must point at -p: {ctx}");
        assert!(
            !out.contains("permissionDecision"),
            "{cmd}: must stay advisory: {out}"
        );
    }
}
