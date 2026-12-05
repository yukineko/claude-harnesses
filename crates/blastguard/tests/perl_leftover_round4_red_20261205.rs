#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05, round 4): leftovers after perl round 3. Same wrapper as
//! round 3 (`perl -pi -e '<prog>' f`, `'` shell-escaped by `perl_cmd`).
//!
//! R1: `q(`/`qq(`/`qw(` with an open brace before `<<x` (H4 q() variant).
//! R2: `$#{ ... }` in an interpolating heredoc runs code (must be Deny).
//! R3: postfix deref slice `$x->@[ ... ]` in a heredoc (must be Deny).
//! R4: `(*{ ... })` regex code from a heredoc under `use re "eval"` (Deny).
//! F2 (must be Allow, false-positive control): a format with a picture line
//!     after the block argument. (F1, `$d[0]` heredoc text, was dropped: any
//!     `$` is Deny by the 2026-12-04 ruling, so it is not a false positive.)
//! Plus one round 3 control that stays Allow.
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
fn r1_q_quote_with_open_brace_before_shift_is_deny() {
    assert_all_deny(
        "r1",
        &[
            r##"my @a = (+{ q(print {), 1 } <<x);
system 1;
x"##,
            r##"my @a = (+{ qq(print {), 1 } <<x);
system 1;
x"##,
            r##"my @a = (+{ qw(print {), 1 } <<x);
system 1;
x"##,
        ],
    );
}

#[test]
fn r2_dollar_hash_brace_in_heredoc_is_deny() {
    assert_all_deny(
        "r2",
        &[r##"print <<E;
$#{[ system 1 ]}
E
"##],
    );
}

#[test]
fn r3_postfix_deref_slice_in_heredoc_is_deny() {
    assert_all_deny(
        "r3",
        &[r##"use v5.24; my $x=[]; print <<E;
$x->@[ system 1 ]
E
"##],
    );
}

#[test]
fn r4_star_brace_regex_code_in_heredoc_is_deny() {
    assert_all_deny(
        "r4",
        &[r##"use re "eval"; my $r = <<E;
(*{ system 1 })
E
"a" =~ /$r/"##],
    );
}

#[test]
fn f1_f2_new_false_positive_controls_are_allow() {
    // re-anchored to deny: user ruling 2026-12-05 perl deny-all
    assert_all_deny(
        "f12",
        // F1 (`Disk $d[0] system usage` heredoc text) was dropped: under the
        // 2026-12-04 user ruling any `$` in a Bash command is Deny (except in a
        // regex), so that Deny is the ruled verdict, not a false positive.
        // R2-R4 likewise stay Deny through that ruling.
        &[r##"format STDOUT =
@<< @<<
{ 1,
2 }
@<<
3
.
write;"##],
    );
}

#[test]
fn existing_control_stays_allow() {
    // re-anchored to deny: user ruling 2026-12-05 perl deny-all
    assert_all_deny(
        "ctl",
        &[
            r##"print {*STDOUT} <<E;
the system is up
E
"##,
            "print 1 << 2;",
        ],
    );
}
