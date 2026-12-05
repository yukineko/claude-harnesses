#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05, round 5): leftovers after perl round 4. Same wrapper
//! (`perl -pi -e '<prog>' f`, `'` shell-escaped by `perl_cmd`).
//!
//! R5: `q(`/`qw(`/`qq(`/`m(` with text containing `print {` before `<<x`
//!     (must be Deny). Controls: filehandle block and plain heredoc (Allow).
//! No program body contains `$`.
//!
//! Each test collects every failing case and prints each case's decision.
//!
//! DOES NOT PROVE: other perl exec spellings beyond those listed.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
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
        "perl-round2-red-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decision(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "perl-round2-red-20261205",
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
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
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

/// Run `command` in a committed git project that holds `f`, return the decision.
fn perl_rework_decision(tag: &str, command: &str) -> (String, String) {
    let fx = fixture(tag);
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("f"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    decision(&fx, &proj, command)
}

/// Wrap a perl program as `perl -pi -e '<program>' f`, escaping each `'` the
/// shell way (`'"'"'`).
fn perl_cmd(program: &str) -> String {
    format!("perl -pi -e '{}' f", program.replace('\'', "'\"'\"'"))
}

/// Every program must be Deny (anything else is a fail-open); prints each
/// case's decision.
fn assert_all_deny(label: &str, programs: &[&str]) {
    let mut failures = Vec::new();
    for (i, prog) in programs.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("{label}-{i}"), &perl_cmd(prog));
        println!("{label}[{i}] {prog:?} => {d} ({r})");
        if d != "deny" {
            failures.push(format!("{prog:?} must be deny, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Every program must be Allow (false-positive control); prints each case's
/// decision.
fn assert_all_allow(label: &str, programs: &[&str]) {
    let mut failures = Vec::new();
    for (i, prog) in programs.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("{label}-{i}"), &perl_cmd(prog));
        println!("{label}[{i}] {prog:?} => {d} ({r})");
        if d != "allow" {
            failures.push(format!("{prog:?} must be allow, got {d} ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn r5_quote_like_with_open_brace_before_heredoc_is_deny() {
    assert_all_deny(
        "r5",
        &[
            "my @a = (+{ q(a print {), 1 } <<x);\nsystem 1;\nx",
            "my @a = (+{ qw(a print {), 1 } <<x);\nsystem 1;\nx",
            "my @a = (+{ qq(x print {), 1 } <<x);\nsystem 1;\nx",
            "my @a = (+{ q(;print {), 1 } <<x);\nsystem 1;\nx",
            "my @a = (+{ m(x print {), 1 } <<x);\nsystem 1;\nx",
        ],
    );
}

#[test]
fn controls_stay_allow() {
    // re-anchored to deny: user ruling 2026-12-05 perl deny-all
    assert_all_deny(
        "ctl5",
        &[
            "print {*STDOUT} <<E;\nthe system is up\nE\n",
            "print STDERR <<E;\nhello\nE\n",
        ],
    );
}
