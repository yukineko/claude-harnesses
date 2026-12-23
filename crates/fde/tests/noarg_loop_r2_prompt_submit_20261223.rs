// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! noarg-loop R2: `fde prompt-submit` treats a bare `/fde` or `/fde:fde` (no
//! following word) like `/fde:loop`: blocked unless `permission_mode` is
//! exactly `bypassPermissions`.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)); the
//! implementer must not edit these tests to pass.
//!
//! Observation: block = exit 0 and `{"decision":"block","reason":...}` on
//! stdout; pass = exit 0 and empty stdout (the state dir is empty, so there is
//! no resume note to inject).
//!
//! Expected on the code before the change:
//!  * FAIL: `bare_fde_blocks_outside_bypass_and_names_the_mode`,
//!    `bare_fde_blocks_without_permission_mode`,
//!    `surrounding_whitespace_is_the_same_as_bare_fde`.
//!  * PASS (control): `bare_fde_passes_in_bypass`,
//!    `fde_with_words_and_non_invocations_pass_in_default`,
//!    `fde_loop_decision_is_unchanged`.
//!
//! What this does NOT prove: that Claude Code really sends these payloads to
//! the hook; the wording of the reason beyond the two names; the `/flow`
//! family (covered by stage3_p7_precompact_promptsubmit).

mod common;

use std::io::Write;
use std::process::{Command, Output, Stdio};

use common::{code, fde_bin, show, stdout, TempPlace};
use serde_json::{json, Value};

const BARE: [&str; 2] = ["/fde", "/fde:fde"];

fn submit(prompt: &str, mode: Option<&str>) -> Output {
    let state = TempPlace::new("fde-noarg-state-");
    let home = TempPlace::new("fde-noarg-home-");
    let cwd = TempPlace::new("fde-noarg-cwd-");
    let mut payload = json!({
        "session_id": "s-noarg",
        "prompt": prompt,
        "hook_event_name": "UserPromptSubmit",
    });
    if let Some(m) = mode {
        payload["permission_mode"] = json!(m);
    }
    let mut child = Command::new(fde_bin())
        .current_dir(&cwd.path)
        .arg("prompt-submit")
        .env("FDE_STATE_DIR", &state.path)
        .env("HOME", &home.path)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde prompt-submit");
    {
        let mut si = child.stdin.take().expect("stdin");
        si.write_all(payload.to_string().as_bytes())
            .expect("write payload");
    }
    child.wait_with_output().expect("wait")
}

/// The block reason, or panic if this output is not a block.
fn assert_block(out: &Output, what: &str) -> String {
    assert_eq!(code(out), Some(0), "{what}: {}", show(out));
    let v: Value = serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("{what}: expected a block, got ({e}): {}", show(out)));
    assert_eq!(v["decision"], "block", "{what}: {}", show(out));
    v["reason"].as_str().expect("reason string").to_string()
}

fn assert_pass(out: &Output, what: &str) {
    assert_eq!(code(out), Some(0), "{what}: {}", show(out));
    assert!(
        stdout(out).trim().is_empty(),
        "{what}: expected a silent pass: {}",
        show(out)
    );
}

#[test]
fn bare_fde_blocks_outside_bypass_and_names_the_mode() {
    for prompt in BARE {
        for mode in ["default", "acceptEdits", "plan"] {
            let what = format!("{prompt:?} in {mode}");
            let reason = assert_block(&submit(prompt, Some(mode)), &what);
            assert!(reason.contains(mode), "{what}: {reason}");
            assert!(reason.contains("bypassPermissions"), "{what}: {reason}");
        }
    }
}

#[test]
fn bare_fde_blocks_without_permission_mode() {
    for prompt in BARE {
        assert_block(&submit(prompt, None), prompt);
    }
}

#[test]
fn bare_fde_passes_in_bypass() {
    for prompt in BARE {
        assert_pass(&submit(prompt, Some("bypassPermissions")), prompt);
    }
}

#[test]
fn surrounding_whitespace_is_the_same_as_bare_fde() {
    for prompt in ["  /fde  ", "/fde\n", "\n/fde", "  /fde:fde \n"] {
        let what = format!("{prompt:?}");
        assert_block(&submit(prompt, Some("default")), &what);
        assert_pass(&submit(prompt, Some("bypassPermissions")), &what);
    }
}

#[test]
fn fde_with_words_and_non_invocations_pass_in_default() {
    for prompt in [
        "/fde status",
        "/fde /tmp/x",
        "/fde:fde status",
        "/fde:fde /tmp/x",
        "/fde:status",
        "please run /fde",
    ] {
        assert_pass(&submit(prompt, Some("default")), prompt);
    }
}

#[test]
fn fde_loop_decision_is_unchanged() {
    for prompt in ["/fde:loop", "/fde:loop fix the bug"] {
        assert_block(&submit(prompt, Some("default")), prompt);
        assert_pass(&submit(prompt, Some("bypassPermissions")), prompt);
    }
}
