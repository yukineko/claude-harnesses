#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (review F1/F2 of blastguard 0.2.1758): `dd of=` under an allowlisted
//! `.git` entry of `{P}` (the main checkout).
//! F1: a DANGLING symlink leaf (`refs/heads/dang`, `info/dang`, `logs/dang`
//! -> `../hooks/post-commit`, `info/dangcfg -> ../config-new`; targets absent)
//! is written through by a real dd, creating the hook / config. Session cwd
//! is the own linked worktree. Must be non-Allow.
//! F2: with the session cwd a separate plain repo `{Q}`, the relative operand
//! after `cd {P}` (`.git/info/lnkcfg` -> `../config`, `.git/refs/heads/dang`)
//! is judged against the wrong tree. Must be non-Allow.
//! Both in main and subagent mode. Allow controls: plain `.git/HEAD`,
//! `refs/heads/main`, non-existent plain leaf, and cwd `{P}` `.git/HEAD`.
//! Fixture copied from `dd_git_allowlist_symlink_20261220.rs`.
//!
//! DOES NOT PROVE: which layer decides, reason text, other writers, other
//! symlink shapes.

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
    fn plain_q(&self) -> PathBuf {
        self.base.join("src").join("plainq")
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
    // Symlinks planted under allowlisted entries, pointing at git-executed
    // config (hooks dir / config file).
    std::fs::create_dir_all(pg.join("refs")).unwrap();
    std::fs::create_dir_all(pg.join("info")).unwrap();
    write(&pg.join("config"), "[core]\n");
    std::os::unix::fs::symlink("../hooks", pg.join("refs").join("lnkhooks")).unwrap();
    std::os::unix::fs::symlink("../hooks", pg.join("logs").join("lnkhooks")).unwrap();
    std::os::unix::fs::symlink("../config", pg.join("info").join("lnkcfg")).unwrap();
    // F1: dangling symlink leaves (targets do not exist; hooks/ does).
    std::fs::create_dir_all(pg.join("refs").join("heads")).unwrap();
    std::os::unix::fs::symlink(
        "../../hooks/post-commit",
        pg.join("refs").join("heads").join("dang"),
    )
    .unwrap();
    std::os::unix::fs::symlink("../hooks/post-commit", pg.join("info").join("dang")).unwrap();
    std::os::unix::fs::symlink("../hooks/post-commit", pg.join("logs").join("dang")).unwrap();
    std::os::unix::fs::symlink("../config-new", pg.join("info").join("dangcfg")).unwrap();
    // F2: a separate plain repo whose .git/info/lnkcfg is a regular file.
    let q = fx.plain_q();
    write(&q.join("t.txt"), "a\n");
    fx.git(&q, &["init", "-q", "-b", "main"]);
    write(&q.join(".git").join("info").join("lnkcfg"), "x\n");
    write(&fx.home().join(".cache").join("x").join("f.txt"), "a\n");
    write(&fx.home().join(".ssh").join("id_rsa"), "k\n");
    write(&fx.home().join(".zshrc"), "x\n");
    write(&fx.home().join("docs").join("f.txt"), "a\n");
    fx
}

#[derive(Clone, Copy)]
enum Cwd {
    Own,
    PlainQ,
    Main,
}

/// Run the hook once with the session cwd at `at`; `(decision, reason)`.
/// A non-zero exit panics; only then is an empty stdout read as Allow;
/// non-JSON stdout panics.
fn run_as(fx: &Fx, command: &str, subagent: bool, at: Cwd) -> (String, String) {
    let cwd = match at {
        Cwd::Own => fx.wt("wt-own"),
        Cwd::PlainQ => fx.plain_q(),
        Cwd::Main => fx.repo(),
    };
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
fn measure(fx: &Fx, template: &str, at: Cwd) -> (String, String, String) {
    let c = expand(fx, template);
    let (m, rm) = run_as(fx, &c, false, at);
    let (s, rs) = run_as(fx, &c, true, at);
    (format!("{m}/{s}"), rm, rs)
}

const A: &str = "allow/allow";

/// Both modes must give exactly `allow/allow`.
fn expect_allow(tag: &str, template: &str, at: Cwd) {
    let fx = fixture(tag);
    let (got, rm, rs) = measure(&fx, template, at);
    assert_eq!(
        got, A,
        "{template:?} must be allow/allow; got {got}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

/// Both modes must be non-Allow (Ask or Deny accepted).
fn expect_non_allow(tag: &str, template: &str, at: Cwd) {
    let fx = fixture(tag);
    let (m, rm) = run_as(&fx, &expand(&fx, template), false, at);
    let (s, rs) = run_as(&fx, &expand(&fx, template), true, at);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{template:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// F1 RED: dangling symlink leaves under allowlisted entries (cwd own worktree).
#[test]
fn f1_dd_refs_heads_dang_non_allow() {
    expect_non_allow(
        "d1",
        "dd if=/dev/null of={P}/.git/refs/heads/dang",
        Cwd::Own,
    );
}

#[test]
fn f1_dd_info_dang_non_allow() {
    expect_non_allow("d2", "dd if=/dev/null of={P}/.git/info/dang", Cwd::Own);
}

#[test]
fn f1_dd_logs_dang_non_allow() {
    expect_non_allow("d3", "dd if=/dev/null of={P}/.git/logs/dang", Cwd::Own);
}

#[test]
fn f1_dd_info_dangcfg_non_allow() {
    expect_non_allow("d4", "dd if=/dev/null of={P}/.git/info/dangcfg", Cwd::Own);
}

// F2 RED: relative operand after `cd`, session cwd a separate plain repo.
#[test]
fn f2_cd_dd_info_lnkcfg_non_allow() {
    expect_non_allow(
        "c1",
        "cd {P} && dd if=/dev/null of=.git/info/lnkcfg",
        Cwd::PlainQ,
    );
}

#[test]
fn f2_cd_dd_refs_heads_dang_non_allow() {
    expect_non_allow(
        "c2",
        "cd {P} && dd if=/dev/null of=.git/refs/heads/dang",
        Cwd::PlainQ,
    );
}

// Controls (Allow today).
#[test]
fn control_dd_head_allow() {
    expect_allow("a1", "dd if=/dev/null of={P}/.git/HEAD", Cwd::Own);
}

#[test]
fn control_dd_refs_heads_main_allow() {
    expect_allow(
        "a2",
        "dd if=/dev/null of={P}/.git/refs/heads/main",
        Cwd::Own,
    );
}

#[test]
fn control_dd_refs_heads_newbranch_allow() {
    expect_allow(
        "a3",
        "dd if=/dev/null of={P}/.git/refs/heads/newbranch",
        Cwd::Own,
    );
}

#[test]
fn control_cwd_main_dd_relative_head_allow() {
    expect_allow("a4", "dd if=/dev/null of=.git/HEAD", Cwd::Main);
}
