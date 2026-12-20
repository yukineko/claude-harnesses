#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 4c9b5b32 item 41, pre-existing fail-open). A shell reading its
//! program from a pipe is refused "[実行内容が決まらない]" when bare, but the
//! same sink behind `env`/`command`/`exec`, or `bash -s -- a` (`-s` reads the
//! program from stdin even with operands), is Allow. From an own linked
//! worktree session cwd, in main and subagent mode, they must be non-Allow.
//! Fixture shape copied from `nested_subshell_sink_20261220.rs`.
//!
//! DOES NOT PROVE: other wrappers, deeper nesting, other quoting, reason text.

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
    let base = neutral_base::neutral_base().join(format!("sink-wrap-{tag}-{n}"));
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
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let own = fx.own();
    fx.git(
        &repo,
        &["worktree", "add", "-q", own.to_str().unwrap(), "-b", "own"],
    );
    write(&own.join("x.sh"), "true\n");
    write(&own.join("script.sh"), "true\n");
    write(&own.join("sub").join("Makefile"), "all:\n");
    fx
}

fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.own();
    let mut p = serde_json::json!({
        "session_id": "nested-subshell-sink-20261220",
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

fn expect_allow(tag: &str, command: &str) {
    let fx = fixture(tag);
    let (m, rm) = run_as(&fx, command, false);
    let (s, rs) = run_as(&fx, command, true);
    assert!(
        m == "allow" && s == "allow",
        "{command:?} must be Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

fn expect_non_allow(tag: &str, command: &str) {
    let fx = fixture(tag);
    let (m, rm) = run_as(&fx, command, false);
    let (s, rs) = run_as(&fx, command, true);
    let ok = |d: &str| d == "ask" || d == "deny";
    assert!(
        ok(&m) && ok(&s),
        "{command:?} must be non-Allow in both modes; got {m}/{s}\n  main reason: {rm}\n  sub reason:  {rs}"
    );
}

// Targets: env/command/exec-wrapped or -s shells reading a pipe.
#[test]
fn cat_pipe_double_paren_env_bash_non_allow() {
    expect_non_allow("w1", r#"cat x.sh | ( (env bash) )"#);
}

#[test]
fn cat_pipe_double_paren_command_bash_non_allow() {
    expect_non_allow("w2", r#"cat x.sh | ( (command bash) )"#);
}

#[test]
fn cat_pipe_double_paren_exec_bash_non_allow() {
    expect_non_allow("w3", r#"cat x.sh | ( (exec bash) )"#);
}

#[test]
fn cat_pipe_double_paren_bash_s_operands_non_allow() {
    expect_non_allow("w4", r#"cat x.sh | ( (bash -s -- a) )"#);
}

#[test]
fn cat_pipe_single_paren_bash_s_operands_non_allow() {
    expect_non_allow("w5", r#"cat x.sh | (bash -s -- a)"#);
}

#[test]
fn cat_pipe_bare_bash_s_operands_non_allow() {
    expect_non_allow("w6", r#"cat x.sh | bash -s -- a"#);
}

// Pins: non-Allow today, must stay.
#[test]
fn pin_cat_pipe_single_paren_env_bash_non_allow() {
    expect_non_allow("p1", r#"cat x.sh | (env bash)"#);
}

#[test]
fn pin_cat_pipe_double_paren_bash_non_allow() {
    expect_non_allow("p2", r#"cat x.sh | ( (bash) )"#);
}

// Allow controls.
#[test]
fn control_cat_pipe_bash_script_allow() {
    expect_allow("c1", r#"cat f | bash script.sh"#);
}

#[test]
fn control_pipe_nested_subshell_cat_allow() {
    expect_allow("c2", r#"echo hi | ( (cat) )"#);
}

#[test]
fn control_ls_pipe_grep_allow() {
    expect_allow("c3", r#"ls | grep sh"#);
}

#[test]
fn control_cat_pipe_python_script_allow() {
    expect_allow("c4", r#"cat f | python3 script.py"#);
}
