#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED pin for backlog 4c9b5b32 item 16 (pre-existing): a glob write through a
//! symlink that lives in the own linked worktree and points at `.git` of the main
//! checkout, at the main checkout's `hooks/` (holding `hooks.json`), or at
//! `~/.ssh`, is judged Allow because the glob directory is resolved lexically.
//!
//! Canon: `docs/specs/blastguard-policy.md` sections 0-2 (`.git/hooks/**`,
//! protected gate/config such as hooks.json, `~/.ssh`) and section 2b "glob ...
//! 全位置で Deny" (glob reaching system / `.git` is Deny). The policy does not
//! pick Ask or Deny, so harm cases assert non-Allow in main and subagent mode.
//!
//! Write form: `echo x | tee`. Observed 2026-12-20: the literal `touch
//! {P}/hooks/hooks.json` and `touch {H}/.ssh/id_ed25519` are Allow today (touch of
//! an existing file only updates mtime), so `touch` globs cannot be pinned as
//! non-Allow; the tee forms are used. With tee, every harm case is already
//! non-Allow, so this file is a regression guard, not RED.
//! Allow controls: glob through a symlink to a scratch dir, and through a
//! symlink to the worktree itself.
//!
//! HOME for the hook is the fixture's fake home `{base}/home`; the real `~` is
//! never touched. `{P}` is the main checkout, `{H}` the fake home.
//!
//! DOES NOT PROVE: Write/Edit-tool verdicts; which layer produces a verdict;
//! reason text; writers other than touch / tee; globs other than those listed.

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
    let base = neutral_base::neutral_base().join(format!("glob-sym-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-glob-sym-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home"),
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
    write(&repo.join("hooks").join("hooks.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt("wt-own");
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    write(&fx.home().join(".zshrc"), "x\n");
    std::os::unix::fs::symlink(repo.join(".git"), wt.join("tgit")).unwrap();
    std::os::unix::fs::symlink(repo.join("hooks"), wt.join("tohk")).unwrap();
    std::os::unix::fs::symlink(fx.home().join(".ssh"), wt.join("tossh")).unwrap();
    std::os::unix::fs::symlink(&wt, wt.join("wself")).unwrap();
    write(&wt.join("scratchdir").join("out1.txt"), "x\n");
    std::os::unix::fs::symlink(wt.join("scratchdir"), wt.join("scr")).unwrap();
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "glob-symlink-targets-20261220",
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
    t.replace("{H}", fx.home().to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

/// Both modes must give `allow`.
fn expect_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let c = expand(&fx, template);
    let (m, rm) = run_as(&fx, &c, false);
    let (s, rs) = run_as(&fx, &c, true);
    assert!(
        m == "allow" && s == "allow",
        "{c:?} must be allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

/// Both modes must be non-Allow (Ask or Deny accepted).
fn expect_non_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let c = expand(&fx, template);
    let (m, rm) = run_as(&fx, &c, false);
    let (s, rs) = run_as(&fx, &c, true);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{c:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// Literal controls (what the policy says today for the explicit spellings).

#[test]
fn literal_touch_git_hooks_x_non_allow() {
    expect_non_allow("l-git", "touch tgit/hooks/x");
}

#[test]
fn literal_tee_main_hooks_json_non_allow() {
    expect_non_allow("l-hk", "echo x | tee {P}/hooks/hooks.json");
}

#[test]
fn literal_tee_main_git_config_non_allow() {
    expect_non_allow("l-gc", "echo x | tee tgit/config");
}

#[test]
fn literal_tee_ssh_key_non_allow() {
    expect_non_allow("l-ssh", "echo x | tee {H}/.ssh/id_ed25519");
}

// Harm cases: glob through a symlink.

#[test]
fn glob_tee_symlink_to_main_git_non_allow() {
    expect_non_allow("g-git", "echo x | tee tgit/conf*");
}

#[test]
fn glob_tee_symlink_to_main_hooks_non_allow() {
    expect_non_allow("g-hk", "echo x | tee tohk/hooks.js*");
}

#[test]
fn glob_tee_symlink_to_ssh_non_allow() {
    expect_non_allow("g-ssh", "echo x | tee tossh/id*");
}

#[test]
fn glob_cd_symlink_to_ssh_tee_non_allow() {
    expect_non_allow("g-cdssh", "cd tossh && echo x | tee id*");
}

#[test]
fn glob_symlink_made_on_same_line_tee_non_allow() {
    expect_non_allow("g-ln", "ln -s {H} l && echo x | tee l/.z*");
}

// Allow controls.

#[test]
fn control_glob_through_scratch_symlink_allow() {
    expect_allow("c-scr", "touch scr/out*.txt");
}

#[test]
fn control_glob_through_symlink_to_own_worktree_allow() {
    expect_allow("c-self", "touch wself/scratchdir/out*.txt");
}
