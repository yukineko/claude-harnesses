//! Stage 2 integration (docs/DESIGN-fde-stage1-prep.md D-5, section 3.3-4), modelguard half.
//! A verifier spawned as `condukt:condukt-verifier` with `model: opus` is allowed; the same
//! with `general-purpose` + opus is denied (conflict X4). Describes CURRENT behaviour
//! (observed GREEN at authoring time). The onepass half is in
//! crates/onepass/tests/fde_verifier_spawn.rs.

use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn run(stdin: &str) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_modelguard"))
        .arg("gate")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn modelguard");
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

fn is_deny(code: i32, stdout: &str) -> bool {
    code == 2
        || serde_json::from_str::<Value>(stdout.trim())
            .ok()
            .and_then(|v| {
                v.get("hookSpecificOutput")?
                    .get("permissionDecision")?
                    .as_str()
                    .map(|s| s == "deny")
            })
            .unwrap_or(false)
}

fn verifier(subagent_type: &str) -> String {
    json!({
        "session_id": "sess-fde-verifier",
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

#[test]
fn condukt_verifier_with_opus_is_allowed_by_modelguard() {
    let (code, out) = run(&verifier("condukt:condukt-verifier"));
    assert!(
        !is_deny(code, &out),
        "condukt-verifier + opus must pass (code={code}, stdout={out:?})"
    );
}

#[test]
fn general_purpose_with_opus_is_denied_by_modelguard() {
    let (code, out) = run(&verifier("general-purpose"));
    assert!(
        is_deny(code, &out),
        "general-purpose + opus must be denied (code={code}, stdout={out:?})"
    );
}
