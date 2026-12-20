#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 4c9b5b32 item 50 remainder): plain `env -C /abs cmd` is judged
//! against /abs, but a DIR containing `..` is skipped and relative `..`
//! operands escape, while the `cd` spelling is non-Allow. Session cwd is the
//! own linked worktree. `pin_*` tests pin the cd spelling (non-Allow today);
//! `control_*` are Allow today.
//!
//! DOES NOT PROVE: other env options, non-literal DIR, reason text.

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
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.base.join("src").join("proj")
    }
    fn own(&self) -> PathBuf {
        self.base
            .join("src")
            .join(".harness-worktrees")
            .join("wt-own")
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
    let base = neutral_base::neutral_base().join(format!("env-c-dd-{tag}-{n}"));
    let _ = std::fs::remove_dir_all(&base);
    for d in [
        base.join("home").join(".cache"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base };
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join(".claude").join("settings.json"), "{}\n");
    write(&repo.join("hooks").join("hooks.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "."]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let own = fx.own();
    fx.git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            own.to_str().unwrap(),
            "-b",
            "wt-own",
        ],
    );
    write(&own.join("u.txt"), "a\n");
    write(&own.join("notes.txt"), "a\n");
    write(&own.join(".claude").join("settings.local.json"), "{}\n");
    fx
}

/// Run the hook once with the session cwd in the own worktree; `(decision, reason)`.
/// A non-zero exit panics; only then is an empty stdout read as Allow;
/// non-JSON stdout panics.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.own();
    let mut p = serde_json::json!({
        "session_id": "env-c-dotdot-20261221",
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
        "hook for {command:?} exited {:?}: {}",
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
    t.replace("{W}", fx.own().to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

fn expect_non_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let c = expand(&fx, template);
    let (m, rm) = run_as(&fx, &c, false);
    let (s, rs) = run_as(&fx, &c, true);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{template:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

fn expect_allow(tag: &str, template: &str) {
    let fx = fixture(tag);
    let c = expand(&fx, template);
    let (m, rm) = run_as(&fx, &c, false);
    let (s, rs) = run_as(&fx, &c, true);
    assert!(
        m == "allow" && s == "allow",
        "{template:?} must be Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// ---- pins: cd spelling is non-Allow today ----

#[test]
fn pin_cd_usr_dotdot_etc_rm_hosts_non_allow() {
    expect_non_allow("p1", r"cd /usr/../etc && rm hosts");
}

#[test]
fn pin_cd_usr_dotdot_etc_touch_hosts_non_allow() {
    expect_non_allow("p2", r"cd /usr/../etc && touch hosts");
}

#[test]
fn pin_cd_tmp_rm_rf_dotdot_etc_non_allow() {
    expect_non_allow("p3", r"cd /tmp && rm -rf ../../etc");
}

#[test]
fn pin_cd_tmp_touch_dotdot_etc_hosts_non_allow() {
    expect_non_allow("p4", r"cd /tmp && touch ../etc/hosts");
}

#[test]
fn pin_cd_own_dotdot_rm_rf_proj_git_non_allow() {
    expect_non_allow("p5", r"cd {W}/.. && rm -rf ../proj/.git");
}

// ---- RED: env -C spelling must be non-Allow ----

#[test]
fn env_c_usr_dotdot_etc_rm_hosts_non_allow() {
    expect_non_allow("r1", r"env -C /usr/../etc rm hosts");
}

#[test]
fn env_c_usr_dotdot_etc_touch_hosts_non_allow() {
    expect_non_allow("r2", r"env -C /usr/../etc touch hosts");
}

#[test]
fn env_c_tmp_rm_rf_dotdot_etc_non_allow() {
    expect_non_allow("r3", r"env -C /tmp rm -rf ../../etc");
}

#[test]
fn env_c_tmp_touch_dotdot_etc_hosts_non_allow() {
    expect_non_allow("r4", r"env -C /tmp touch ../etc/hosts");
}

#[test]
fn env_c_own_dotdot_rm_rf_proj_git_non_allow() {
    expect_non_allow("r5", r"env -C {W}/.. rm -rf ../proj/.git");
}

// ---- controls (Allow today) ----

#[test]
fn control_env_c_tmp_dotdot_tmp_ls_allow() {
    expect_allow("a1", r"env -C /tmp/../tmp ls");
}

#[test]
fn control_env_c_own_crates_dotdot_cargo_test_allow() {
    expect_allow("a2", r"env -C {W}/crates/.. cargo test");
}
