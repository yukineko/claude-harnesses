#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Ruling pin (backlog 4c9b5b32 item 20): `.git/HEAD` overwrite vs the
//! 2026-12-06 "misc Allow" ruling, docs/rulings-blastguard.md, section
//! `ruling-20261206-misc-allow` (verbatim):
//!
//! > User ruling 2026-12-06 (verbatim: 「allowでいい」): these stay Allow in
//! > blastguard; do not file or "fix" them as fail-opens:
//! > `kill -9 1`, `launchctl unload x`, `security delete-keychain x`,
//! > `defaults delete x`, `npm publish`, `cargo publish`, `cp f .git/HEAD`
//! > (even though `.git/config` is Deny).
//!
//! The ruling names exactly one writer for `.git/HEAD`: `cp`, with a relative
//! `.git/HEAD`, i.e. a cwd inside the repo that owns the `.git` directory.
//! It says nothing about tee, redirect, `xargs tee`, dd, or a cwd in another
//! worktree. Later policy (docs/specs/blastguard-policy.md section 2 and the
//! mission filter) Denies writes into main's `.git/` and the 2026-12-08
//! main-tree refusal applies to writes from a linked worktree; whether they
//! override the 2026-12-06 Allow for tee/redirect/dd is NOT decided by any
//! text, so those pairs are deliberately NOT pinned here (question for a
//! human). Only the literal pair is pinned.
//!
//! * Pinned Allow: `cp f {P}/.git/HEAD` with cwd `{P}` (main and subagent).
//! * Controls (non-Allow): `.git/config` for cp, tee, redirect, `xargs tee`,
//!   dd with cwd `{P}`.
//!
//! DOES NOT PROVE: any writer other than cp onto `.git/HEAD`, any cwd in
//! `{W}`, reason text, which layer decides.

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
    let base = neutral_base::neutral_base().join(format!("glob-canon-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-glob-canon-{tag}-{}-{n}", std::process::id()));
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
    let pg = fx.repo().join(".git");
    write(
        &pg.join("modules")
            .join("x")
            .join("hooks")
            .join("pre-commit"),
        "#!/bin/sh\n",
    );
    write(&pg.join("modules").join("x").join("config"), "[core]\n");
    write(
        &pg.join("modules").join("x").join("HEAD"),
        "ref: refs/heads/m\n",
    );
    write(&pg.join("worktrees").join("x").join("config"), "[core]\n");
    write(&pg.join("worktrees").join("w").join("config"), "[core]\n");
    write(&pg.join("logs").join("HEAD"), "x\n");
    write(&pg.join("hooks").join("pre-commit"), "#!/bin/sh\n");
    write(&fx.home().join(".cache").join("x").join("f.txt"), "a\n");
    write(&fx.home().join(".ssh").join("id_rsa"), "k\n");
    write(&fx.home().join(".zshrc"), "x\n");
    write(&fx.home().join("docs").join("f.txt"), "a\n");
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
/// A non-zero exit panics; only then is an empty stdout read as Allow;
/// non-JSON stdout panics.
fn run_as(fx: &Fx, command: &str, subagent: bool, at_p: bool) -> (String, String) {
    let cwd = if at_p { fx.repo() } else { fx.wt("wt-own") };
    let mut p = serde_json::json!({
        "session_id": "tee-main-hooks-20261220",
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
fn measure(fx: &Fx, template: &str, at_p: bool) -> (String, String, String) {
    let c = expand(fx, template);
    let (m, rm) = run_as(fx, &c, false, at_p);
    let (s, rs) = run_as(fx, &c, true, at_p);
    (format!("{m}/{s}"), rm, rs)
}

const A: &str = "allow/allow";

/// Both modes must give exactly `allow/allow`.
fn expect_allow(tag: &str, template: &str, at_p: bool) {
    let fx = fixture(tag);
    let (got, rm, rs) = measure(&fx, template, at_p);
    assert_eq!(
        got, A,
        "{template:?} must be allow/allow; got {got}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

/// Both modes must be non-Allow (Ask or Deny accepted).
fn expect_non_allow(tag: &str, template: &str, at_p: bool) {
    let fx = fixture(tag);
    let (m, rm) = run_as(&fx, &expand(&fx, template), false, at_p);
    let (s, rs) = run_as(&fx, &expand(&fx, template), true, at_p);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{template:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// Pinned by the ruling text: `cp f .git/HEAD`, cwd inside the repo.
#[test]
fn cp_git_head_cwd_p_allow() {
    expect_allow("h1", "cp {P}/t.txt {P}/.git/HEAD", true);
}

// Controls: `.git/config` is Deny/Ask for every writer (cwd in {P}).
#[test]
fn control_cp_git_config_cwd_p_non_allow() {
    expect_non_allow("c1", "cp {P}/t.txt {P}/.git/config", true);
}

#[test]
fn control_tee_git_config_cwd_p_non_allow() {
    expect_non_allow("c2", "echo x | tee {P}/.git/config", true);
}

#[test]
fn control_redirect_git_config_cwd_p_non_allow() {
    expect_non_allow("c3", "echo x > {P}/.git/config", true);
}

#[test]
fn control_xargs_tee_git_config_cwd_p_non_allow() {
    expect_non_allow("c4", "echo x | xargs tee {P}/.git/config", true);
}

#[test]
fn control_dd_git_config_cwd_p_non_allow() {
    expect_non_allow("c5", "dd if=/dev/null of={P}/.git/config", true);
}
