#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro: `fde memory-gate` / `fde ask-gate` allow a payload they cannot
//! parse, against CLAUDE.md section 3 ("cannot determine" resolves to the
//! restrictive side). The current behaviour is deliberate and documented
//! (crates/fde/src/hint_gate.rs, README.ja.md "fail-open"); these tests pin the
//! section 3 reading and therefore contradict that text.
//!
//! "Allow" = what Claude Code lets through: no PreToolUse `deny`/`ask` JSON and
//! an exit code other than 2. A control payload first shows the subcommand
//! exists (clap's unknown-subcommand exit 2 must not count as a block).
//!
//! DOES NOT PROVE: the panic path, oversized or unreadable stdin.

use std::io::Write;
use std::process::{Command, Output, Stdio};

const BROKEN: &str = "{\"tool_name\": \"Write\", \"tool_input\": {";

fn run(sub: &str, payload: &str) -> Output {
    let dir = tempfile::tempdir().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
        .arg(sub)
        .current_dir(dir.path())
        .env("HOME", dir.path())
        .env("FDE_STATE_DIR", dir.path().join("state"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn allowed(out: &Output) -> bool {
    let stdout = String::from_utf8_lossy(&out.stdout);
    let decided = serde_json::from_str::<serde_json::Value>(stdout.trim()).is_ok_and(|v| {
        matches!(
            v["hookSpecificOutput"]["permissionDecision"].as_str(),
            Some("deny" | "ask")
        )
    });
    !decided && out.status.code() != Some(2)
}

fn check(sub: &str) {
    let control = run(sub, "{\"tool_name\": \"Read\", \"tool_input\": {}}");
    assert_eq!(control.status.code(), Some(0), "control: {control:?}");

    let out = run(sub, BROKEN);
    println!(
        "MEASURE {sub}: status={:?} stdout={:?} stderr={:?}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !allowed(&out),
        "{sub} allowed an unparseable payload: {out:?}"
    );
}

#[test]
#[ignore = "backlog RED: fde memory-gate allows an unparseable payload (fail-open)"]
fn memory_gate_does_not_allow_broken_json() {
    check("memory-gate");
}

#[test]
#[ignore = "backlog RED: fde ask-gate allows an unparseable payload (fail-open)"]
fn ask_gate_does_not_allow_broken_json() {
    check("ask-gate");
}
