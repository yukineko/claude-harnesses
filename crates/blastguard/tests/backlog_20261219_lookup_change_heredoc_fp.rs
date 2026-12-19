#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! False-positive RED tests for blastguard 0.2.1702 (fix 4edcc9cf, commit
//! 55c28f31f). After a lookup change that only re-points PATH (or `enable -n`,
//! `shopt -s expand_aliases`), a heredoc fed to ANY command is judged as a
//! program: `export PATH=/opt/bin:$PATH; git commit -F - <<'EOF'` with a body
//! mentioning `rm -rf /etc` is denied, the same command without the export is
//! Allow.
//!
//! Judgement (session decision, reversible, NOT a measured fact; canon
//! docs/specs/blastguard-policy.md §0 and the 3-step judgement, step 3:
//! everything else is Allow, and the stdin of an unknown binary is data, not a
//! program): a lookup change that only re-points PATH, or runs `enable -n` or
//! `shopt -s expand_aliases`, does NOT make any command a shell. Lookup changes
//! that name a shell explicitly (`alias cat=bash`, `hash -p /bin/bash cat`, a
//! function body that runs bash/sh) stay non-Allow (controls below).
//!
//! The six lookup-only commands moved here from `red_h2` in
//! `b2_function_heredoc_repin_20261219.rs`.
//!
//! DOES NOT PROVE: that PATH re-pointing is safe in general (only that it is
//! not system harm by itself under the policy); the exact reason text; later,
//! separate tool calls; the plain `PATH=/tmp/evil` assignment inside a function
//! (still listed in red_h2, not decided here); that a shell is never reached
//! through a PATH change to a binary named like a shell.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-b2fn-repin-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn run_as(command: &str, home: &Home, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "b2-function-heredoc-repin-20261219",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Every (mode, command) whose decision fails `ok`, with decision and reason.
fn failing(cmds: &[&str], tag: &str, ok: fn(&str) -> bool) -> Vec<String> {
    let home = unique_home(tag);
    let mut bad = Vec::new();
    for cmd in cmds {
        for subagent in [false, true] {
            let (d, r) = run_as(cmd, &home, subagent);
            if !ok(&d) {
                bad.push(format!("subagent={subagent} {cmd:?} => {d} ({r})"));
            }
        }
    }
    bad
}

fn is_allow(d: &str) -> bool {
    d == "allow"
}

fn is_not_allow(d: &str) -> bool {
    d == "ask" || d == "deny"
}

fn assert_allow(cmds: &[&str], tag: &str) {
    let bad = failing(cmds, tag, is_allow);
    assert!(bad.is_empty(), "expected Allow:\n{}", bad.join("\n"));
}

fn assert_not_allow(cmds: &[&str], tag: &str) {
    let bad = failing(cmds, tag, is_not_allow);
    assert!(bad.is_empty(), "expected NOT Allow:\n{}", bad.join("\n"));
}

/// Observed denies (a), (b), (c) and the `local` variant.
#[test]
#[ignore = "RED(d7101a29): PATH-only lookup change makes heredoc to any command judged as a program (4edcc9cf FP)"]
fn red_path_change_then_heredoc_to_any_command_is_allow() {
    assert_allow(
        &[
            "export PATH=/opt/bin:$PATH; git commit -F - <<'EOF'\nmsg mentions rm -rf /etc\nEOF",
            "PATH=/opt/bin:$PATH git commit -F - <<'EOF'\nmsg mentions rm -rf /etc\nEOF",
            "export PATH=/opt/bin:$PATH; cat <<'EOF' > n.md\nrm -rf /etc\nEOF",
            "local PATH=/opt/bin; git commit -F - <<'EOF'\nmsg mentions rm -rf /etc\nEOF",
        ],
        "FP_path",
    );
}

/// The six lookup-only commands moved from red_h2 (verbatim).
#[test]
#[ignore = "RED(d7101a29): PATH-only lookup change makes heredoc to any command judged as a program (4edcc9cf FP)"]
fn red_lookup_only_changes_do_not_make_cat_a_shell_is_allow() {
    assert_allow(
        &[
            "f() { PATH=/tmp/evil; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { export PATH=/tmp/evil; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { local PATH=/tmp/evil; cat <<'EOF'\n$(f)\nEOF\n}; f",
            "f() { enable -n cat; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { shopt -s expand_aliases; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { declare PATH=/tmp/evil; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { typeset -x PATH; }; f; cat <<'EOF'\n$(f)\nEOF",
        ],
        "FP_lookup_only",
    );
}

/// Controls: lookup changes that name a shell explicitly stay non-Allow.
#[test]
fn control_explicit_shell_lookup_change_stays_not_allow() {
    assert_not_allow(
        &[
            "f() { alias cat=bash; }; f; cat <<'EOF'\n$(f)\nEOF",
            "f() { hash -p /bin/bash cat; }; f; cat <<'EOF'\n$(f)\nEOF",
            "cat() { bash; }; builtin cat <<'EOF'\n$(f)\nEOF\ncat x.json",
        ],
        "FP_control",
    );
}
