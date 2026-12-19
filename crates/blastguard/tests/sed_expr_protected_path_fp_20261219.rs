#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (2026-12-19): the live hook denied
//!   cd <worktree> && sed -i '' 's|hostile!(target_glob, opener("cat > {DIR}/.git/hooks/\*.rs", "ls\\n"));|...|' crates/blastguard/tests/x.rs
//! with "this command writes onto the protected path s|hostile!(target_glob, ...".
//! The sed script is an ARGUMENT whose text mentions `.git/hooks`; the edit
//! target is `crates/.../x.rs`. Under docs/specs/blastguard-policy.md (mission:
//! deny only system harm) the expected verdict is Allow (empty stdout).
//!
//! DOES NOT PROVE: the root cause, that the original (long) command is
//! Allow-worthy in every cwd, or which sub-shape is minimal beyond the cases
//! below. Whether the verdict is Ask or Deny for the control is not pinned
//! (only "not Allow"). Run in a subprocess with the repo as cwd.
use std::io::Write;
use std::process::{Command, Stdio};

fn decide(command: &str) -> String {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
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
    let out = child.wait_with_output().expect("wait");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_allow(command: &str) {
    let out = decide(command);
    assert!(
        out.trim().is_empty(),
        "expected Allow (empty stdout) for {command:?}; got {out:?}"
    );
}

#[test]
fn sed_expression_mentioning_git_hooks_is_allow() {
    assert_allow("sed -i '' 's|a/.git/hooks/x|b|' src/x.rs");
}

#[test]
fn sed_expression_mentioning_git_hooks_slash_delimiter_is_allow() {
    assert_allow("sed -i '' 's/.git\\/hooks/b/' src/x.rs");
}

#[test]
fn sed_expression_with_cd_prefix_is_allow() {
    assert_allow("cd /tmp && sed -i '' 's|a/.git/hooks/x|b|' src/x.rs");
}

/// Control: a real write onto a protected path must stay not-Allow.
#[test]
fn control_sed_in_place_on_git_hooks_file_is_not_allow() {
    let out = decide("sed -i '' 's/a/b/' .git/hooks/pre-commit");
    assert!(
        !out.trim().is_empty(),
        "control: writing .git/hooks/pre-commit must not be Allow; got empty stdout"
    );
}
