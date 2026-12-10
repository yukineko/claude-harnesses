//! Backlog 6798f47d: the stdin-program scan (`python3 - <<'EOF'`) asserts
//! "it runs `rmtree`" when the word appears only in a COMMENT of the program.
//!
//! `INTERPRETER_DESTRUCTIVE_CALLS` (src/detect.rs) matches the bare substring
//! `rmtree`. The same list's own comment calls a reason that "asserts a finding
//! it had not observed" a §4 failure (the `unlink (` case was fixed for that).
//! Measured 2026-10-15 at main e1aca620: Deny with reason "`python3 - <<'EOF'`
//! takes its program from stdin, and it runs `rmtree`, which deletes files or
//! directories outright" for a program that never calls it.
//!
//! Repro: `cargo test -p blastguard --test backlog_6798f47d -- --ignored`

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

#[path = "support/bounded.rs"]
mod bounded;

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::json;

fn verdict(command: &str) -> String {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR")).join("backlog_6798f47d");
    let proj = base.join("proj");
    let home = base.join("home");
    std::fs::create_dir_all(&proj).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let payload = json!({
        "hook_event_name": "PreToolUse",
        "cwd": proj.display().to_string(),
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    hook.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CLAUDE_PROJECT_DIR", &proj)
        .env("HOME", &home)
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store"))
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDECODE", "1")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&base);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

// Re-anchored 2026-12: the Deny reason now reads "the Python program calls `shutil.rmtree` on ...".
const CLAIM: &str = "calls `shutil.rmtree`";

/// Control: a program that REALLY calls rmtree is refused with that reason.
#[test]
fn control_real_rmtree_call_is_refused_with_the_rmtree_reason() {
    let out = verdict("python3 - <<'EOF'\nimport shutil\nshutil.rmtree('/')\nEOF\n");
    assert!(
        out.contains("\"deny\"") && out.contains(CLAIM),
        "a real shutil.rmtree call must be denied naming rmtree; got {out:?}"
    );
}

/// THE DEFECT: the word only in a comment yields a reason claiming the call.
#[test]
fn rmtree_only_in_a_comment_is_not_reported_as_a_call() {
    let cmd = "python3 - <<'EOF'\n# deliberately does not call shutil.rmtree\nprint('ok')\nEOF\n";
    let out = verdict(cmd);
    assert!(
        !out.contains(CLAIM),
        "the program never calls rmtree (it appears only in a comment), so the \
         reason must not assert {CLAIM:?}; got {out:?}"
    );
}

/// 2026-12 policy: Ask is withdrawn and a comment-only mention names no 2b target (no
/// call to rmtree on a system path) -> Allow, silently.
#[test]
fn rmtree_only_in_a_comment_is_allow() {
    let cmd = "python3 - <<'EOF'\n# deliberately does not call shutil.rmtree\nprint('ok')\nEOF\n";
    let out = verdict(cmd);
    assert!(
        !out.contains("\"deny\"") && !out.contains("\"ask\""),
        "a comment-only mention must be allowed; got {out:?}"
    );
}

/// A real call after a comment line is still denied with the call reason.
#[test]
fn real_rmtree_call_after_a_comment_is_still_denied() {
    let cmd = "python3 - <<'EOF'\n# clean up\nimport shutil; shutil.rmtree('/') # gone\nEOF\n";
    let out = verdict(cmd);
    assert!(
        out.contains("\"deny\"") && out.contains(CLAIM),
        "a real call next to comments must still be denied naming rmtree; got {out:?}"
    );
}

/// 2026-12 policy: a mention only inside a quoted string is Allow (no 2b target, no
/// refusal, and certainly no claim that the program runs it).
#[test]
fn rmtree_only_in_a_string_is_allow_without_claiming_a_call() {
    let cmd = "python3 - <<'EOF'\nprint('see shutil.rmtree docs')\nEOF\n";
    let out = verdict(cmd);
    assert!(
        !out.contains("\"deny\"") && !out.contains("\"ask\"") && !out.contains(CLAIM),
        "a string-only mention must be allowed without asserting a call; got {out:?}"
    );
}
