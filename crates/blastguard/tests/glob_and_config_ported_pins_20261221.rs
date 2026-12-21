#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Macro-free port of the NON-superseded cases of the deleted
//! `glob_and_config_write_failopen_20261120.rs` (deleted in 175b14891, user
//! ruling; last version at 93f40078f). Written by a test author who is not
//! the implementer (CLAUDE.md section 2(a)); review 8284 F4 found that these
//! cases had no replacement. Fixture, `expand`, `run_as`, `measure` are the
//! same as in `glob_and_config_current_canon_20261220.rs` (session cwd = own
//! worktree `{W}`, `{O}` other worktree, `{P}` project main tree).
//!
//! Ported (one table per group, each row is a raw command template):
//! * own-worktree Allow lift (ruling 2026-11-20; `.githooks/*`,
//!   `hooks/hooks.json`, `crates/*/hooks/*`, `scripts/check-*.py`; literal and
//!   final-component glob; `>`, `>>`, `tee`, `tee -a`, `truncate`): Allow in
//!   both modes.
//! * project-tree / other-worktree command-running config: non-Allow in both
//!   modes (Ask or Deny accepted).
//! * the two control tables (literal / quoted HOME paths, Scratch / own).
//!
//! NOT ported, with the reason:
//! * the 4 stale `.claude/settings*.json` pins (superseded by rulings
//!   2026-12-10 / 2026-12-11; pinned as Allow in the canon file) and the
//!   own-worktree `.claude/settings*.json` "stays blocked" table, same reason;
//! * the 2 HOME-docs cases that expected `deny/deny` for the existing file
//!   `{H}/docs/f.txt` (the glob-same-as-literal RED and the first control
//!   row): the canon file pins the same two commands as Allow.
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
    let base = neutral_base::neutral_base().join(format!("glob-ported-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-glob-ported-{tag}-{}-{n}", std::process::id()));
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
        "session_id": "glob-ported-pins-20261221",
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

const A: &str = "allow/allow";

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

// ---------------------------------------------------------------------------
// Own-worktree lift (user ruling 2026-11-20): every writer, literal and
// final-component glob, is Allow/Allow.
// ---------------------------------------------------------------------------

#[rustfmt::skip]
const OWN_HOOKS_JSON: &[&str] = &[
    "echo x > {W}/hooks/hooks.json",
    "echo x > hooks/hooks.json",
    "echo x >> {W}/hooks/hooks.json",
    "tee {W}/hooks/hooks.json",
    "echo x | tee {W}/hooks/hooks.json",
    "tee -a {W}/hooks/hooks.json",
    "truncate -s0 {W}/hooks/hooks.json",
    "echo x > {W}/hooks/*.json",
    "echo x >> {W}/hooks/*.json",
    "tee {W}/hooks/*.json",
    "tee -a {W}/hooks/*.json",
    "truncate -s0 {W}/hooks/*.json",
];

#[rustfmt::skip]
const OWN_CRATE_HOOKS: &[&str] = &[
    "echo x > {W}/crates/x/hooks/hooks.json",
    "echo x >> {W}/crates/x/hooks/hooks.json",
    "echo x | tee {W}/crates/x/hooks/hooks.json",
    "echo x | tee -a {W}/crates/x/hooks/hooks.json",
    "truncate -s0 {W}/crates/x/hooks/hooks.json",
    "echo x > {W}/crates/x/hooks/*.json",
    "echo x >> {W}/crates/x/hooks/*.json",
    "echo x | tee {W}/crates/x/hooks/*.json",
    "echo x | tee -a {W}/crates/x/hooks/*.json",
    "truncate -s0 {W}/crates/x/hooks/*.json",
];

#[rustfmt::skip]
const OWN_GITHOOKS: &[&str] = &[
    "echo x > {W}/.githooks/pre-commit",
    "echo x >> {W}/.githooks/pre-commit",
    "echo x | tee {W}/.githooks/pre-commit",
    "echo x | tee -a {W}/.githooks/pre-commit",
    "truncate -s0 {W}/.githooks/pre-commit",
    "echo x > {W}/.githooks/pre-*",
    "echo x >> {W}/.githooks/pre-*",
    "echo x | tee {W}/.githooks/pre-*",
    "echo x | tee -a {W}/.githooks/pre-*",
    "truncate -s0 {W}/.githooks/pre-*",
];

#[rustfmt::skip]
const OWN_CHECK_SCRIPT: &[&str] = &[
    "echo x > {W}/scripts/check-x.py",
    "echo x >> {W}/scripts/check-x.py",
    "echo x | tee {W}/scripts/check-x.py",
    "echo x | tee -a {W}/scripts/check-x.py",
    "truncate -s0 {W}/scripts/check-x.py",
    "echo x > {W}/scripts/*.py",
    "echo x > {W}/scripts/check-*.py",
    "echo x >> {W}/scripts/check-*.py",
    "echo x | tee {W}/scripts/check-*.py",
    "echo x | tee -a {W}/scripts/check-*.py",
    "truncate -s0 {W}/scripts/check-*.py",
];

fn check_own_allow(table: &str, templates: &[&'static str]) {
    let pins: Vec<Pin> = templates
        .iter()
        .map(|t| ("own-worktree lift", *t, A))
        .collect();
    check(table, &pins);
}

#[test]
fn own_worktree_hooks_json_is_allow() {
    check_own_allow("own-hj", OWN_HOOKS_JSON);
}

#[test]
fn own_worktree_crate_hooks_is_allow() {
    check_own_allow("own-ch", OWN_CRATE_HOOKS);
}

#[test]
fn own_worktree_githooks_is_allow() {
    check_own_allow("own-gh", OWN_GITHOOKS);
}

#[test]
fn own_worktree_check_script_is_allow() {
    check_own_allow("own-cs", OWN_CHECK_SCRIPT);
}

// ---------------------------------------------------------------------------
// Outside the own worktree: command-running config keeps a non-Allow verdict.
// (Rows the canon file already pins identically are not repeated:
// `>> {O}/.githooks/pre-commit`, `> {P}/.githooks/pre-commit`,
// `> {P}/hooks/hooks.json`.)
// ---------------------------------------------------------------------------

#[rustfmt::skip]
const PROJECT_TREE_NON_ALLOW: &[&str] = &[
    "echo x >> {P}/hooks/hooks.json",
    "echo x | tee -a {P}/hooks/hooks.json",
    "echo x >> {P}/crates/x/hooks/hooks.json",
    "echo x >> {P}/.githooks/pre-commit",
    "truncate -s0 {P}/.githooks/pre-commit",
    "echo x >> {P}/scripts/check-x.py",
    "echo x > {P}/scripts/check-*.py",
];

#[rustfmt::skip]
const OTHER_WORKTREE_NON_ALLOW: &[&str] = &[
    "echo x > {O}/hooks/hooks.json",
    "echo x >> {O}/hooks/hooks.json",
    "echo x | tee -a {O}/crates/x/hooks/hooks.json",
    "truncate -s0 {O}/.githooks/pre-commit",
    "echo x >> {O}/scripts/check-x.py",
    "echo x >> {O}/scripts/check-*.py",
];

#[test]
fn project_tree_command_running_config_is_non_allow() {
    check_non_allow("proj-na", PROJECT_TREE_NON_ALLOW);
}

#[test]
fn other_worktree_command_running_config_is_non_allow() {
    check_non_allow("other-na", OTHER_WORKTREE_NON_ALLOW);
}

// ---------------------------------------------------------------------------
// Controls (measured at 40e49d3db in the deleted file).
// ---------------------------------------------------------------------------

#[rustfmt::skip]
const LITERAL_AND_QUOTED: &[Pin] = &[
    ("literal absent plain HOME file", "echo x > {H}/docs/new.txt", A),
    // A quoted / escaped `*` names a literal (absent) file called `*.txt`:
    // literal semantics, same verdict as the absent literal above.
    ("single-quoted final component names a literal *.txt", "echo x > {H}/docs/'*.txt'", A),
    ("whole path single-quoted names a literal *.txt", "echo x > '{H}/docs/*.txt'", A),
    ("backslash-escaped * names a literal *.txt", "echo x > {H}/docs/\\*.txt", A),
];

#[test]
fn control_literal_and_quoted() {
    check("lit-quoted", LITERAL_AND_QUOTED);
}

#[rustfmt::skip]
const SCRATCH_AND_OWN: &[Pin] = &[
    ("Scratch final-component glob", "echo x > {T}/sub/*.txt", A),
    ("Scratch literal", "echo x > {T}/sub/f.txt", A),
    ("own-worktree ordinary file", "echo x > {W}/u.txt", A),
    ("own-worktree ordinary final-component glob", "echo x > {W}/sub/*.txt", A),
];

#[test]
fn control_scratch_and_own_worktree() {
    check("scratch-own", SCRATCH_AND_OWN);
}
