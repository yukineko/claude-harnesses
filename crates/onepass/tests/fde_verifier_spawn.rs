//! Stage 2 integration (docs/DESIGN-fde-stage1-prep.md D-5, section 3.3-4): fde's verifier spawn
//! must use `subagent_type = "condukt:condukt-verifier"` (+ model opus). onepass half: that
//! type is exempt from the one-refutation-per-prompt slot, so a ratification re-verification
//! ("fix then verify again") is not denied; `general-purpose` is not exempt and its 2nd spawn
//! in the same prompt is denied (the documented conflict, X1).
//!
//! These describe CURRENT behaviour (observed GREEN at authoring time, not RED). The modelguard
//! half lives in crates/modelguard/tests/fde_verifier_spawn.rs (it exercises that binary).

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

fn run_gate(state_dir: &Path, stdin: &str) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_onepass"))
        .arg("gate")
        .env("ONEPASS_STATE_DIR", state_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn onepass");
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

fn verifier_payload(session: &str, subagent_type: &str) -> String {
    serde_json::json!({
        "session_id": session,
        "hook_event_name": "PreToolUse",
        "tool_name": "Agent",
        "tool_input": {
            "description": "adversarial verification of spec",
            "subagent_type": subagent_type,
            "model": "opus",
            "prompt": "verify the inferred spec against the target"
        }
    })
    .to_string()
}

fn decision(stdout: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .map(str::to_string)
}

#[test]
fn condukt_verifier_opus_spawned_twice_in_one_prompt_is_never_denied_by_onepass() {
    let dir = tempfile::tempdir().unwrap();
    for n in 1..=2 {
        let (code, out) = run_gate(
            dir.path(),
            &verifier_payload("s-fde", "condukt:condukt-verifier"),
        );
        assert_eq!(code, 0, "spawn #{n}: exit code (stdout={out:?})");
        assert_ne!(
            decision(&out).as_deref(),
            Some("deny"),
            "spawn #{n} denied: {out:?}"
        );
    }
}

#[test]
fn general_purpose_opus_second_verification_spawn_is_denied_by_onepass() {
    let dir = tempfile::tempdir().unwrap();
    let (c1, o1) = run_gate(dir.path(), &verifier_payload("s-gp", "general-purpose"));
    assert_eq!(c1, 0, "first spawn exit: {o1:?}");
    assert_ne!(
        decision(&o1).as_deref(),
        Some("deny"),
        "first spawn must take the slot: {o1:?}"
    );
    let (c2, o2) = run_gate(dir.path(), &verifier_payload("s-gp", "general-purpose"));
    assert_eq!(c2, 0, "second spawn exit: {o2:?}");
    assert_eq!(
        decision(&o2).as_deref(),
        Some("deny"),
        "second spawn must be denied: {o2:?}"
    );
}
