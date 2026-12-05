#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): remaining perl `-pi -e` fail-opens after the 56e92fdf
//! lexer: odd-delimiter quote-like operators whose delimiter is `'` hide a
//! following `system`; `<<` after a value is a shift, not a heredoc; a
//! `format` body is not code so a quote in it hides nothing; the old `'`
//! package separator (`IPC'Cmd`) and `Module::Load` run code.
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
        "perl-leftover-red-{tag}-{}",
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
        "session_id": "perl-leftover-red-20261205",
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
/// shell way (`'"'"'`) so the test source needs no hand-nested quoting.
fn perl_cmd(program: &str) -> String {
    format!("perl -pi -e '{}' f", program.replace('\'', "'\"'\"'"))
}

fn assert_none_allow(label: &str, programs: &[&str]) {
    let mut failures = Vec::new();
    for (i, prog) in programs.iter().enumerate() {
        let cmd = perl_cmd(prog);
        let (d, r) = perl_rework_decision(&format!("{label}-{i}"), &cmd);
        if d == "allow" {
            failures.push(format!("{prog:?} was allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A quote-like operator with an odd delimiter (`,` `;` `=`) containing `'`
/// must not hide the `system` that follows. Controls pin FP-safety.
#[test]
fn perl_quote_op_odd_delimiter_hides_system_is_not_allow() {
    // Controls are checked first so an FP regression is reported even when
    // the fail-open rows also fail.
    let controls = [
        "y/a/b/",
        "print q(x)",
        "%h = (q => 1); print 1",
        "%h = (s => 1); print 1",
    ];
    let mut control_failures = Vec::new();
    for (i, prog) in controls.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("qc-{i}"), &perl_cmd(prog));
        // re-anchored to deny: user ruling 2026-12-05 perl deny-all
        if d != "deny" {
            control_failures.push(format!("control {prog:?} was {d}, must stay allow ({r})"));
        }
    }
    let mut failures = Vec::new();
    let programs = [
        "y,',,; system 1; #'",
        "m,',; system 1; #'",
        "s;';;; system 1; #'",
        "print q;';; system 1; #'",
        "print q=\",=; system 1; #\"",
    ];
    for (i, prog) in programs.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("qo-{i}"), &perl_cmd(prog));
        if d == "allow" {
            failures.push(format!("{prog:?} was allowed ({r})"));
        }
    }
    failures.extend(control_failures);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `1 <<x` is a left shift, so the following lines are code, not heredoc data.
#[test]
fn perl_shift_after_value_is_not_heredoc() {
    let (d, r) = perl_rework_decision("hc", &perl_cmd("print <<x;\nsystem 1\nx"));
    let mut failures = Vec::new();
    // re-anchored to deny: user ruling 2026-12-05 perl deny-all
    if d != "deny" {
        failures.push(format!("control heredoc was {d}, must stay allow ({r})"));
    }
    for (i, prog) in [
        "print 1 <<x;\nsystem 1;\nx",
        "print 1 <<\"x\";\nsystem 1;\nx",
    ]
    .iter()
    .enumerate()
    {
        let (d, r) = perl_rework_decision(&format!("sh-{i}"), &perl_cmd(prog));
        if d == "allow" {
            failures.push(format!("{prog:?} was allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A `format` body is picture text up to the `.` line, not code: a lone `'`
/// in it must not open a string that hides the `system` after the `.`.
#[test]
fn perl_format_body_quote_hides_system_is_not_allow() {
    assert_none_allow("fmt", &["format STDOUT =\n'\n.\nsystem 1;\n#'"]);
}

/// `IPC'Cmd` (old package separator) and `Module::Load` run code.
#[test]
fn perl_ipc_cmd_old_separator_and_module_load_are_not_allow() {
    assert_none_allow(
        "ipc",
        &[
            "use IPC'Cmd; IPC'Cmd::run(command => q(id))",
            "use Module::Load; load q(/tmp/x.pl)",
        ],
    );
}
