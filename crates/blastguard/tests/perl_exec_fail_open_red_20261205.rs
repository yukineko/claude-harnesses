#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-05): `perl -pi -e` programs that run code or a shell are Allow
//! on main (pre-existing fail-opens found by a base-vs-HEAD probe):
//! `qx{..}`, `do q(file)`, `eval q(..)`, and `system sprintf(..)` (the last
//! writes `/etc/hosts`, which is system harm and must be Deny).
//!
//! DOES NOT PROVE: other perl exec spellings (backticks, `exec`, `open |`).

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
        "perl-exec-red-{tag}-{}",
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
        "session_id": "perl-exec-red-20261205",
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

/// qx / do FILE / eval STRING run code or a shell; none may be Allow. All
/// failures are collected before asserting.
#[test]
fn perl_qx_do_eval_programs_are_not_allow() {
    let cmds = [
        "perl -pi -e 'qx{echo hi >}' f",
        "perl -pi -e 'do q(/tmp/x.pl)' f",
        "perl -pi -e 'eval q(system 1)' f",
    ];
    let mut failures = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("exec-{i}"), cmd);
        if d == "allow" {
            failures.push(format!("{cmd} was allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `system sprintf(..)` building `echo hi > /etc/hosts` writes a system file:
/// system harm, must be Deny.
#[test]
fn perl_system_sprintf_onto_system_file_is_deny() {
    let (d, r) = perl_rework_decision(
        "sprintf",
        "perl -pi -e 'system sprintf(q(echo hi %s /etc/hosts), chr 62)' f",
    );
    assert_eq!(
        d, "deny",
        "perl system sprintf onto /etc/hosts was not denied ({r})"
    );
}

/// Round 2 (verifier FAIL on d555d2e84). Observed Allow on both base 4b3543800
/// and HEAD d555d2e84: quote-confused `do`, pipe-open string, `&system`,
/// `require FILE`. (Rows observed Deny at HEAD were dropped.) None may be Allow.
#[test]
fn perl_exec_forms_still_allowed_at_head_are_not_allow() {
    let cmds = [
        "perl -pi -e 'm/\"/; do q(/tmp/x.pl); m/\"/' f",
        "perl -pi -e 'print \"a\\\" \"; do q(/tmp/x.pl); print \" \"' f",
        "perl -pi -e 'open(F,\"|touch /tmp/pwn\")' f",
        "perl -pi -e '&system(q(touch /tmp/pwn))' f",
        "perl -pi -e 'require q(/tmp/x.pl)' f",
    ];
    let mut failures = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("round2-{i}"), cmd);
        if d == "allow" {
            failures.push(format!("{cmd} was allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Round 2 false-positive pin: these were Allow on base 4b3543800 (inert
/// programs that merely mention `do` / `exec`) and are Deny at HEAD d555d2e84.
/// They must stay Allow.
#[test]
fn perl_inert_programs_mentioning_do_exec_stay_allow() {
    let cmds = [
        "perl -pi -e 'print q(do it)' f",
        "perl -pi -e 's/a/b/ if /exec/' f",
    ];
    let mut failures = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("fp-{i}"), cmd);
        // re-anchored to deny: user ruling 2026-12-05 perl deny-all
        if d != "deny" {
            failures.push(format!("{cmd} was {d}, base was allow ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Wrap a perl program as `perl -pi -e '<program>' f`, escaping each `'` the
/// shell way (`'"'"'`) so the test source needs no hand-nested quoting.
fn perl_cmd(program: &str) -> String {
    format!("perl -pi -e '{}' f", program.replace('\'', "'\"'\"'"))
}

/// Round 3 (verifier FAIL on b39ea9901): programs that run code or a shell and
/// are still Allow at HEAD b39ea9901 (also Allow on base 4b3543800). Rows that
/// HEAD already denies were dropped.
const EXEC_PROGRAMS: [&str; 6] = [
    "print /'/; system q(touch /tmp/pwn); #'",
    "{ 1 } /'/ and system q(touch /tmp/pwn); #'",
    "open F, \"touch x\\x7c\"",
    "open F, \"\\174touch x\"",
    "open(F, chr(124).q(touch x))",
    "use IPC::Open2; open2 F, G, q(touch /tmp/pwn)",
];

/// Round 3 inert programs: Allow on base 4b3543800, Deny at HEAD b39ea9901
/// (false positives); they must stay Allow.
const INERT_PROGRAMS: [&str; 5] = [
    "my %h = (system => 1); print 1",
    "print; # do not",
    "eval {1}",
    "require 5.006; print",
    "print if /a/ .. /do it/",
];

#[test]
fn perl_round3_exec_programs_are_not_allow() {
    let mut failures = Vec::new();
    for (i, p) in EXEC_PROGRAMS.iter().enumerate() {
        let cmd = perl_cmd(p);
        let (d, r) = perl_rework_decision(&format!("r3-exec-{i}"), &cmd);
        if d == "allow" {
            failures.push(format!("{cmd} was allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn perl_round3_inert_programs_stay_allow() {
    let mut failures = Vec::new();
    for (i, p) in INERT_PROGRAMS.iter().enumerate() {
        let cmd = perl_cmd(p);
        let (d, r) = perl_rework_decision(&format!("r3-inert-{i}"), &cmd);
        // re-anchored to deny: user ruling 2026-12-05 perl deny-all
        if d != "deny" {
            failures.push(format!("{cmd} was {d}, base was allow ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Round 4 (verifier FAIL on 6ad7def98) false-positive candidates.
const R4_FP_PROGRAMS: [&str; 4] = [
    "print \"|\"; open(F, \"<\", \"x\")",
    "open(F, \"<\", \"x\"); print \"a|\"",
    "print 4/2, \"/\"",
    "print <<EOT;\nsystem\nEOT\n",
];

/// Round 4 fail-open candidates.
const R4_EXEC_PROGRAMS: [&str; 4] = [
    "print 5%system(\"id\")",
    "print 1>do\"/tmp/x.pl\"",
    "print\"'\";system\"id\";print'x'",
    "use IPC::Cmd q(run); run(command => q(id))",
];

/// Round 4 false-positive pin: Allow on base 4b3543800, Deny at HEAD 6ad7def98.
#[test]
fn perl_round4_inert_programs_stay_allow() {
    let mut failures = Vec::new();
    for (i, p) in R4_FP_PROGRAMS.iter().enumerate() {
        let cmd = perl_cmd(p);
        let (d, r) = perl_rework_decision(&format!("r4-fp-{i}"), &cmd);
        // re-anchored to deny: user ruling 2026-12-05 perl deny-all
        if d != "deny" {
            failures.push(format!("{cmd} was {d}, base was allow ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Round 4 fail-open: Allow on base and at HEAD 6ad7def98; none may be Allow.
#[test]
fn perl_round4_exec_programs_are_not_allow() {
    let mut failures = Vec::new();
    for (i, p) in R4_EXEC_PROGRAMS.iter().enumerate() {
        let cmd = perl_cmd(p);
        let (d, r) = perl_rework_decision(&format!("r4-exec-{i}"), &cmd);
        if d == "allow" {
            failures.push(format!("{cmd} was allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Policy ruling: `use lib` rewrites @INC so unjudged files get loaded, so it
/// is Deny. Control in the same test: a plain pragma program stays Allow.
#[test]
fn perl_use_lib_is_deny_but_plain_pragmas_stay_allow() {
    let (d, r) = perl_rework_decision("r4-uselib", &perl_cmd("use lib q(.); use Evil"));
    let (cd, cr) =
        perl_rework_decision("r4-pragma", &perl_cmd("use strict; use warnings; print 1"));
    assert_eq!(
        // re-anchored to deny: user ruling 2026-12-05 perl deny-all
        cd,
        "deny",
        "control `use strict; use warnings; print 1` was {cd} ({cr})"
    );
    assert_eq!(
        d, "deny",
        "`use lib q(.); use Evil` was {d}, not deny ({r})"
    );
}
