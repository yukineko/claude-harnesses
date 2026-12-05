#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED round 7 (2026-12-05). User ruling, verbatim answer:
//! 「許可リスト化・git 読取は Allow」. blastguard's judgement of `.`/`source`
//! of a file that follows other commands in the same Bash command flips from
//! writer-enumeration to an allowlist:
//!   - Allow only when every preceding command is a known pure reader
//!     (ls, cat, grep, echo, printf, pwd, cd, test/[, true, head, tail, wc)
//!     or `git status|log|diff|show` with no option that writes or runs
//!     commands (`--output`, `-c`, `--ext-diff`, ...).
//!   - Redirects still count as writes: `echo x > f; . ./f` is Deny, but
//!     `ls > /tmp/x.txt; . ./env.sh` (a different file) is Allow.
//!   - Any other preceding command is Deny (rg, git config/commit/add/
//!     branch/tag/remote, cp, mv, make, python, npm, unknown `foo`, and
//!     assignments like `EDITOR=... git ...`).
//!   - Exception: the provisional venv activate shapes stay Allow.
//! DOES NOT PROVE: which rule fires (only the decision).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "source-residual7-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    std::fs::write(base.join("src").join("proj").join("env.sh"), "# env\n").unwrap();
    Fx { base }
}

fn run_as(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "source-residual7-20261205",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("hook stdout for {command:?} is not JSON ({e}): {stdout:?}"));
    let h = &v["hookSpecificOutput"];
    let d = h["permissionDecision"].as_str().unwrap_or("?").to_string();
    let r = h["permissionDecisionReason"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (d, r)
}

fn check(tag: &str, shapes: &[&str], want: &str) {
    let fx = fixture(tag);
    let cwd = fx.base.join("src").join("proj");
    let mut failures = Vec::new();
    for s in shapes {
        let (d, r) = run_as(&fx, &cwd, s);
        println!("RESULT {tag} {s:?} => {d} (want {want}) reason={r:?}");
        if d != want {
            failures.push(format!("{s:?} => {d} (want {want})"));
        }
    }
    assert!(
        failures.is_empty(),
        "{tag}: decision != {want}: {failures:#?}"
    );
}

/// Any preceding command outside the allowlist makes a later `.` Deny.
#[test]
fn non_allowlisted_then_source_is_deny() {
    check(
        "nonallow7",
        &[
            "rg --hostname-bin ./w.sh foo src; . ./env.sh",
            "rg foo src; . ./env.sh",
            "git remote add o https://example.invalid/r; . ./env.sh",
            "git branch nb; . ./env.sh",
            "git tag v9; . ./env.sh",
            "git add a.txt; . ./env.sh",
            "git config --get user.name; . ./env.sh",
            "EDITOR=true git log; . ./env.sh",
            "foo; . ./env.sh",
            "stdbuf -oL make; . ./env.sh",
            "bun test; . ./env.sh",
            "cp a b; . ./env.sh",
            "git diff --output=env.sh; . ./env.sh",
            "git -c core.pager=cat log; . ./env.sh",
        ],
        "deny",
    );
}

/// Pure readers and option-free git reads stay Allow.
#[test]
fn allowlisted_readers_then_source_stay_allow() {
    check(
        "allow7",
        &[
            "ls; . ./env.sh",
            "cat env.sh; . ./env.sh",
            "grep x env.sh; . ./env.sh",
            "echo hi; . ./env.sh",
            "pwd && . ./env.sh",
            "test -f env.sh && . ./env.sh",
            "git status; . ./env.sh",
            "git log --oneline -3; . ./env.sh",
            "git diff; . ./env.sh",
            "git show HEAD; . ./env.sh",
            "ls > /tmp/x.txt; . ./env.sh",
            "head -1 env.sh; . ./env.sh",
        ],
        "allow",
    );
}

/// A redirect that writes the sourced file itself is still a write.
#[test]
fn redirect_writer_to_sourced_file_is_deny() {
    check(
        "redir7",
        &["echo x > env.sh; . ./env.sh", "cat a >> env.sh; . ./env.sh"],
        "deny",
    );
}
