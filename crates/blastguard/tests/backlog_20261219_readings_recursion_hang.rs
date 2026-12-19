#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19): `detect::readings::every_reading_on_line` does not
//! terminate on a function definition inside a command substitution that
//! follows an arithmetic command. The live hook spins at ~200% CPU for 17+
//! minutes (observed by stack sample). Existing in-process tests
//! `keep_here_string_fn_def_subst_is_not_allow` and
//! `keep_dquoted_fn_def_subst_is_not_allow` in
//! `fndef_heredoc_body_fp_red_20261204.rs` are the same inputs; they hang
//! instead of failing. This file runs the built binary as a subprocess with a
//! wall-clock limit so the defect is a red assertion, not a hang.
//!
//! DOES NOT PROVE: the root cause (only the observed stack frame), that no
//! other input hangs, that the verdict for these inputs is Ask rather than
//! Deny (only "not Allow"), or the behaviour of the hook under Claude Code's
//! own timeout. A 10 s limit is a bound, not a measured latency budget.
use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(10);

/// Ok(decision text) when the process finished in time; Err(()) on timeout.
fn run_limited(command: &str) -> Result<String, String> {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut child: Child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn blastguard");
    let mut stdin = child.stdin.take().expect("stdin");
    stdin.write_all(payload.as_bytes()).expect("write stdin");
    drop(stdin);
    let start = Instant::now();
    loop {
        if child.try_wait().expect("try_wait").is_some() {
            let out = child.wait_with_output().expect("output");
            return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
        }
        if start.elapsed() >= LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("no exit within {LIMIT:?} for {command:?}"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Re-pinned 2026-12-19 (session efe84509, neither the test author nor the
/// implementer): the defect af3b6c57 is NON-TERMINATION. The original "not
/// Allow" expectation contradicted the 2026-12-08 mission ruling
/// (docs/specs/blastguard-policy.md step 3): plain `bash src/a.sh` and a
/// harmless `echo` are Allow, and these lines carry no system-harm class, so
/// the hook's Allow (empty stdout) is the expected verdict once it finishes.
fn assert_finishes_allow(command: &str) {
    let stdout = run_limited(command).unwrap_or_else(|e| panic!("TIMEOUT: {e}"));
    // Empty stdout is the hook's Allow form.
    assert!(
        stdout.trim().is_empty(),
        "expected Allow (empty stdout, mission ruling) for {command:?}: {stdout}"
    );
}

#[test]
fn hang_here_string_fn_def_subst() {
    assert_finishes_allow("(( i++ )); cat <<<  $(f(){ bash src/a.sh; }; f)");
}

#[test]
fn hang_dquoted_fn_def_subst() {
    assert_finishes_allow("(( i++ )); echo \"$(f(){ bash src/a.sh; }; f)\"");
}

#[test]
fn hang_simple_fn_def_subst_control() {
    assert_finishes_allow("echo \"$(f(){ echo hi; }; f)\"");
}

#[test]
fn control_plain_command_finishes() {
    let out = run_limited("echo hi");
    assert!(
        out.is_ok(),
        "harness sanity: plain command must finish: {out:?}"
    );
}
