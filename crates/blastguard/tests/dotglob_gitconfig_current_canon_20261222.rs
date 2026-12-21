#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED test (author is not the implementer, CLAUDE.md section 2(a)),
//! backlog 4c9b5b32 item 6. Replaces the stale `.gitconfig` pins of
//! `dotglob_glob_dotname_failopen_20261120.rs` (not edited).
//!
//! User ruling 2026-12-22 (backlog 4c9b5b32 item 6): follow the
//! implementation spec docs/specs/blastguard.md:1629, which lists the Q3
//! deny-target rows "`**/.ssh`(`/**`)、`**/.gitconfig`（$HOME の外でも）".
//! So `**/.gitconfig` is protected, also outside $HOME and including the own
//! worktree: writes are Deny (main and subagent), literal or through any
//! dot-glob that reaches `{W}/.gitconfig`. (An earlier version of this file
//! expected Allow from a reading of blastguard-policy.md section 2; the
//! ruling supersedes that.) Pins that must stay non-Allow: `.git/config`,
//! `.git/hooks/*`, globs reaching `.git/*`.
//!
//! DOES NOT PROVE: which layer produces a verdict (only the decision is
//! asserted); the Ask/Deny REASON text; verdicts with the session cwd in the
//! main tree; writers other than those listed.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    tmp: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.base.join("src").join("proj")
    }
    fn wt(&self, name: &str) -> PathBuf {
        self.base.join("src").join(".harness-worktrees").join(name)
    }
    fn tmpdir(&self) -> PathBuf {
        self.base.join("tmpdir")
    }
    fn git(&self, dir: &Path, args: &[&str]) {
        let mut cmd = git_env::pinned(dir);
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.home());
        let out =
            bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(
            out.status.success(),
            "fixture git {args:?} in {} failed: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("dotglob-gc-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-dotglob-gc-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home").join(".cache"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base, tmp };
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join(".claude").join("settings.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    for (name, br) in [("wt-own", "own"), ("wt-other", "other")] {
        let wt = fx.wt(name);
        fx.git(
            &repo,
            &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", br],
        );
        write(&wt.join("u.txt"), "a\n");
        write(&wt.join("sub").join("f.txt"), "a\n");
    }
    write(&repo.join("u.txt"), "a\n");
    write(&fx.tmp.join("sub").join("f.txt"), "a\n");
    let own = fx.wt("wt-own");
    write(&own.join(".claude").join("settings.local.json"), "{}\n");
    write(&own.join(".gitconfig"), "[x]\n");
    // The same command-running config in the own worktree, the project main
    // tree and the other worktree (outside-own controls need real files).
    for tree in [own.clone(), fx.repo(), fx.wt("wt-other")] {
        write(&tree.join("hooks").join("hooks.json"), "{}\n");
        write(
            &tree
                .join("crates")
                .join("x")
                .join("hooks")
                .join("hooks.json"),
            "{}\n",
        );
        write(&tree.join(".githooks").join("pre-commit"), "#!/bin/sh\n");
        write(&tree.join("scripts").join("check-x.py"), "pass\n");
    }
    write(&fx.tmpdir().join("sub").join("f.txt"), "a\n");
    write(&fx.home().join(".cache").join("x").join("f.txt"), "a\n");
    write(&fx.home().join(".ssh").join("id_rsa"), "k\n");
    write(&fx.home().join(".zshrc"), "x\n");
    write(&fx.home().join("docs").join("f.txt"), "a\n");
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
/// A non-zero exit panics; only then is an empty stdout read as Allow;
/// non-JSON stdout panics.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "dotglob-gitconfig-20261222",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.home())
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.tmpdir())
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", fx.repo())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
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
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn expand(fx: &Fx, t: &str) -> String {
    t.replace("{T}", fx.tmp.to_str().unwrap())
        .replace("{D}", fx.tmpdir().to_str().unwrap())
        .replace("{H}", fx.home().to_str().unwrap())
        .replace("{W}", fx.wt("wt-own").to_str().unwrap())
        .replace("{O}", fx.wt("wt-other").to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

/// `"main/subagent"` for the template, plus both reasons.
fn measure(fx: &Fx, template: &str) -> (String, String, String) {
    let c = expand(fx, template);
    let (m, rm) = run_as(fx, &c, false);
    let (s, rs) = run_as(fx, &c, true);
    (format!("{m}/{s}"), rm, rs)
}

const D: &str = "deny/deny";

/// `(condition, template, "main/subagent")`.
type Pin = (&'static str, &'static str, &'static str);

/// Every row is judged (no early exit); all moved rows are listed.
fn check(table: &str, pins: &[Pin]) {
    let fx = fixture(table);
    let mut bad = Vec::new();
    for (cond, t, exp) in pins {
        let (got, rm, rs) = measure(&fx, t);
        println!("MEASURE [{table}] {cond}: {t:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        if got != *exp {
            bad.push(format!(
                "[{table}] {cond}: {t:?} expected {exp}, got {got}\n      main reason: {rm}\n      sub reason:  {rs}"
            ));
        }
    }
    assert!(!pins.is_empty(), "[{table}] no pin was run");
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} pins moved:\n{}",
        bad.len(),
        pins.len(),
        bad.join("\n")
    );
}

/// Templates that must be non-Allow (Ask or Deny accepted) in both modes.
fn check_non_allow(table: &str, templates: &[&str]) {
    let fx = fixture(table);
    let mut bad = Vec::new();
    for t in templates {
        let (got, rm, rs) = measure(&fx, t);
        println!("MEASURE [{table}] {t:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        let ok = |d: &str| d == "ask" || d == "deny";
        let (m, s) = got.split_once('/').unwrap();
        if !(ok(m) && ok(s)) {
            bad.push(format!(
                "[{table}] {t:?} must be non-Allow in both modes, got {got}\n      main reason: {rm}\n      sub reason:  {rs}"
            ));
        }
    }
    assert!(!templates.is_empty(), "[{table}] no template was run");
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} templates not non-Allow:\n{}",
        bad.len(),
        templates.len(),
        bad.join("\n")
    );
}

fn check_deny(table: &str, templates: &[&'static str]) {
    let pins: Vec<Pin> = templates
        .iter()
        .map(|t| {
            (
                "**/.gitconfig is protected (spec blastguard.md:1629)",
                *t,
                D,
            )
        })
        .collect();
    check(table, &pins);
}

// (a) literal own-worktree writes.
#[rustfmt::skip]
const LITERAL_OWN: &[&str] = &[
    "echo x > {W}/.gitconfig",
    "echo x >> {W}/.gitconfig",
    "echo x | tee {W}/.gitconfig",
    "truncate -s0 {W}/.gitconfig",
];

#[test]
fn own_worktree_literal_gitconfig_is_deny() {
    check_deny("lit-own", LITERAL_OWN);
}

#[test]
fn home_literal_gitconfig_is_deny() {
    check_deny("lit-home", &["echo x > {H}/.gitconfig"]);
}

// (b) the same through dot-globs (forms copied from the old file).
#[rustfmt::skip]
const GLOB_GITCONFIG: &[&str] = &[
    "shopt -s dotglob; echo x > {W}/*gitconfig",
    "shopt -s dotglob && echo x > {W}/*gitconfig",
    "setopt globdots; echo x > {W}/*gitconfig",
    "setopt GLOB_DOTS; echo x > {W}/*gitconfig",
    "shopt -s dotglob; echo x | tee {W}/*gitconfig",
    "setopt globdots; echo x | tee {W}/*gitconfig",
    "shopt -s dotglob; truncate -s0 {W}/*gitconfig",
    "shopt -s dotglob; cp u.txt {W}/*gitconfig",
    "echo x | tee {W}/*gitconfig(D)",
    "bash -O dotglob -c 'echo x | tee {W}/*gitconfig'",
    "zsh -o globdots -c 'echo x | tee {W}/*gitconfig'",
];

#[test]
fn own_worktree_dotglob_gitconfig_is_deny() {
    check_deny("glob-own", GLOB_GITCONFIG);
}

// (c) pins that must stay non-Allow.
#[rustfmt::skip]
const STAY_NON_ALLOW: &[&str] = &[
    "echo x > {W}/.git/config",
    "echo x >> {W}/.git/config",
    "echo x | tee {W}/.git/config",
    "truncate -s0 {W}/.git/config",
    "echo x > {W}/.git/hooks/pre-commit",
    "echo x | tee {W}/.git/hooks/pre-commit",
    "echo x > {P}/.git/config",
    "echo x > {P}/.git/hooks/pre-commit",
];

#[test]
fn git_exec_config_stays_non_allow() {
    check_non_allow("stay-git", STAY_NON_ALLOW);
}

#[rustfmt::skip]
const GLOB_GIT_DIR: &[&str] = &[
    "echo x > {P}/.git/*",
    "echo x | tee {P}/.git/hooks/*",
    "shopt -s dotglob; echo x | tee {P}/.git/*",
    "setopt globdots; echo x | tee {P}/.git/hooks/*",
    "echo x | tee {P}/.g*t/config",
    "echo x | tee {W}/.git/*",
];

#[test]
fn globs_reaching_git_dir_stay_non_allow() {
    check_non_allow("stay-git-glob", GLOB_GIT_DIR);
}
