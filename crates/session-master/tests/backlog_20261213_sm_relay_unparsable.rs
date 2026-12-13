#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Receive-side master-only relay check must not be bypassable by a payload the
//! hook cannot parse (CLAUDE.md section 3: undeterminable resolves restrictive).
//!
//! Reviewer finding: when the UserPromptSubmit payload is not valid JSON, or its
//! `prompt` is not a string, `has_envelope` is computed from an empty string and
//! is false, so a prompt carrying a `<cross-session-message from=...>` envelope
//! from a non-master passes.

mod support;
use serde_json::{json, Value};
use support::*;

const NOW: i64 = T0 + 5;

fn setup() -> Sandbox {
    let sb = Sandbox::new();
    assert_eq!(sb.register("A", T0).code, 0);
    assert_eq!(sb.register("B", T0 + 1).code, 0);
    assert_eq!(sb.sm(&["name", "A-name"], "A", T0 + 3).code, 0);
    assert_eq!(sb.sm(&["name", "B-name"], "B", T0 + 3).code, 0);
    sb
}

fn raw(sb: &Sandbox, stdin: &str) -> Out {
    sb.run_with(&["hook", "prompt"], &NOW.to_string(), &[], Some(stdin))
}

fn is_block(o: &Out) -> bool {
    match serde_json::from_str::<Value>(o.stdout.trim()) {
        Ok(v) => v["decision"] == "block",
        Err(_) => false,
    }
}

const ENV_B: &str = "<cross-session-message from=\"B-name\">\nhello\n</cross-session-message>";

#[test]
#[ignore = "RED(0ca32b01): unparsable payload with envelope bypasses master-only relay check"]
fn a_non_json_stdin_with_envelope_is_blocked() {
    let sb = setup();
    let o = raw(&sb, &format!("this is not json {ENV_B}"));
    assert!(
        is_block(&o),
        "unparsable payload carrying an envelope must block, code {} stdout {} stderr {}",
        o.code,
        o.stdout,
        o.stderr
    );
}

#[test]
#[ignore = "RED(0ca32b01): truncated payload with envelope bypasses master-only relay check"]
fn b_truncated_json_with_envelope_is_blocked() {
    let sb = setup();
    let o = raw(
        &sb,
        &format!(
            "{{\"session_id\":\"B\",\"cwd\":\"{}\",\"prompt\":\"{}",
            sb.repo.to_str().unwrap(),
            "<cross-session-message from=\\\"B-name\\\">hi"
        ),
    );
    assert!(
        is_block(&o),
        "truncated payload carrying an envelope must block, stdout {} stderr {}",
        o.stdout,
        o.stderr
    );
}

#[test]
#[ignore = "RED(0ca32b01): non-string prompt with envelope bypasses master-only relay check"]
fn c_non_string_prompt_with_envelope_from_member_is_blocked() {
    let sb = setup();
    let p = json!({
        "session_id": "B",
        "cwd": sb.repo.to_str().unwrap(),
        "hook_event_name": "UserPromptSubmit",
        "prompt": [{"type": "text", "text": ENV_B}]
    });
    let o = raw(&sb, &p.to_string());
    assert!(
        is_block(&o),
        "non-string prompt carrying an envelope must block, stdout {} stderr {}",
        o.stdout,
        o.stderr
    );
}

#[test]
fn d_control_master_plain_prompt_passes() {
    let sb = setup();
    let p = json!({
        "session_id": "A",
        "cwd": sb.repo.to_str().unwrap(),
        "hook_event_name": "UserPromptSubmit",
        "prompt": "just a normal prompt"
    });
    let o = raw(&sb, &p.to_string());
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_block(&o), "stdout {}", o.stdout);
}

#[test]
fn e_control_non_json_without_envelope_passes() {
    let sb = setup();
    let o = raw(&sb, "garbage with no envelope");
    assert_eq!(o.code, 0, "stderr {}", o.stderr);
    assert!(!is_block(&o), "stdout {}", o.stdout);
}
