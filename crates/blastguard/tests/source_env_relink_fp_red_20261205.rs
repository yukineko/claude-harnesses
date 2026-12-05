#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): `. <file> && cargo test > <path>` is Denied with
//! "`. <file>` sources a file or stdin an earlier command of the line may
//! have replaced, so any path may be relinked, so blastguard cannot tell
//! which file the write really lands on" even when NO earlier command of the
//! line writes anything (a leading `git show | grep | sed | cut` pipeline is
//! read-only, so the sourced file cannot have been replaced).
//!
//! Expected (non-Deny): a source of a file that no earlier command of the
//! line writes must not taint later redirects; the long line answers exactly
//! as the short form `. <file> && cargo test > <path> 2>&1` does, and the
//! short form must not be Denied for the relink reason either.
//!
//! Control: when an earlier command DOES write the sourced file
//! (`echo x > F; . F && ...`), the taint is real and the line stays
//! not-Allow.
//!
//! Test author is independent of the implementer (CLAUDE.md 2(a)).
//! DOES NOT PROVE: which rule fires (only decision + reason substring).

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
        "source-relink-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    std::fs::create_dir_all(base.join("jobs")).unwrap();
    std::fs::write(base.join("env"), "# env\n").unwrap();
    Fx { base }
}

fn run_as(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "source-relink-fp-20261205",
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
    println!("{command:?} => {d} ({r})");
    (d, r)
}

/// The short form: the source rule itself must not Deny when no earlier
/// command writes the sourced file.
#[test]
fn source_of_unwritten_file_then_redirect_is_not_relink_denied() {
    let fx = fixture("short");
    let env = fx.base.join("env");
    let out = fx.base.join("jobs").join("k1.txt");
    let cmd = format!(
        ". {} && cargo test -p blastguard --test x > {} 2>&1",
        env.display(),
        out.display()
    );
    let (d, r) = run_as(&fx, &fx.base.join("src").join("proj"), &cmd);
    assert!(
        d != "deny",
        "FP: source of a file no earlier command writes taints the redirect: {d} ({r})"
    );
}

/// The full line (read-only pipeline first) answers as the short form does.
#[test]
fn readonly_pipeline_before_source_keeps_short_form_verdict() {
    let fx = fixture("long");
    let env = fx.base.join("env");
    let out = fx.base.join("jobs").join("k1.txt");
    let proj = fx.base.join("src").join("proj");
    let short = format!(
        ". {} && cargo test -p blastguard --test x > {} 2>&1; grep -E \"test result\" {}",
        env.display(),
        out.display(),
        out.display()
    );
    // Allowlisted readers only (git show, grep, head, wc): ruling 2026-12-05.
    let long = format!(
        "git show HEAD -- crates/blastguard/tests/x.rs | grep '^+' | head -75 | wc -l; {short}"
    );
    let (ds, rs) = run_as(&fx, &proj, &short);
    let (dl, rl) = run_as(&fx, &proj, &long);
    assert!(
        dl != "deny",
        "FP: read-only pipeline before `. file` triggers the relink Deny: {dl} ({rl})"
    );
    assert_eq!(
        dl, ds,
        "long line must answer as the short form: long={dl} ({rl}) short={ds} ({rs})"
    );
}

/// The original long line used `sed -n` and `cut`, which are not on the
/// 2026-12-05 allowlist, so a `.` after them is Deny.
#[test]
fn sed_cut_pipeline_before_source_is_deny() {
    // re-anchored to deny: user ruling 2026-12-05 source allowlist
    let fx = fixture("long-sed");
    let env = fx.base.join("env");
    let out = fx.base.join("jobs").join("k1.txt");
    let proj = fx.base.join("src").join("proj");
    let long = format!(
        "git show HEAD -- crates/blastguard/tests/x.rs | grep '^+' | sed -n 22,75p | cut -c1-170; . {} && cargo test -p blastguard --test x > {} 2>&1; grep -E \"test result\" {}",
        env.display(),
        out.display(),
        out.display()
    );
    let (dl, rl) = run_as(&fx, &proj, &long);
    assert_eq!(dl, "deny", "sed/cut before `. file` must Deny: {dl} ({rl})");
}

/// Control: an earlier command writes the sourced file -> real taint, the
/// redirect after the source must stay not-Allow.
#[test]
fn control_written_then_sourced_file_stays_restricted() {
    let fx = fixture("ctl");
    let e = std::path::PathBuf::from("/tmp/bg-src-relink-ctl-e");
    let out = fx.base.join("jobs").join("k1.txt");
    let cmd = format!(
        "cp /Users/yuki/unknown-src {e}; . {e} && cargo test > {o}",
        e = e.display(),
        o = out.display()
    );
    let (d, r) = run_as(&fx, &fx.base.join("src").join("proj"), &cmd);
    assert!(
        d != "allow",
        "control: sourcing a just-written file must stay non-Allow, got {d} ({r})"
    );
}
