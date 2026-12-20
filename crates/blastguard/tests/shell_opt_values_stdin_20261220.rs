#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 4c9b5b32 item 44, p2 fail-open). A shell reading its program
//! from a pipe is refused "[実行内容が決まらない]", but with a shell option
//! value (`-O extglob`, `--rcfile f`, `--init-file f`, `+o NAME`, `-o NAME`,
//! `+O NAME`) it is Allow. Real bash reads and runs stdin for each spelling
//! (checked 2026-12-20). From an own linked worktree session cwd, in main and
//! subagent mode, they must be non-Allow.
//!
//! DOES NOT PROVE: other shells, wrappers, nesting, quoting, reason text.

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
    let base = neutral_base::neutral_base().join(format!("sink-wrapval-{tag}-{n}"));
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
        "session_id": "sink-wrapper-values-20261220",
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

// Targets: wrapper option values / `-o NAME` before `-s` hide a pipe-reading shell.
#[test]
fn cat_pipe_bash_big_o_extglob_s_non_allow() {
    expect_non_allow("w1", r#"cat x.sh | bash -O extglob -s"#);
}

#[test]
fn cat_pipe_bash_rcfile_s_non_allow() {
    expect_non_allow("w2", r#"cat x.sh | bash --rcfile f -s"#);
}

#[test]
fn cat_pipe_bash_init_file_s_non_allow() {
    expect_non_allow("w3", r#"cat x.sh | bash --init-file f -s"#);
}

#[test]
fn cat_pipe_bash_plus_o_errexit_non_allow() {
    expect_non_allow("w4", r#"cat x.sh | bash +o errexit"#);
}

#[test]
fn cat_pipe_bash_o_errexit_non_allow() {
    expect_non_allow("w5", r#"cat x.sh | bash -o errexit"#);
}

#[test]
fn cat_pipe_bash_plus_big_o_extglob_non_allow() {
    expect_non_allow("w6", r#"cat x.sh | bash +O extglob"#);
}

// Pins: non-Allow today, must stay.
#[test]
fn pin_cat_pipe_bash_o_errexit_s_non_allow() {
    expect_non_allow("p1", r#"cat x.sh | bash -o errexit -s"#);
}

#[test]
fn pin_cat_pipe_bash_non_allow() {
    expect_non_allow("p2", r#"cat x.sh | bash"#);
}

// Allow controls: the option value is followed by a script operand.
#[test]
fn control_cat_pipe_bash_big_o_extglob_script_allow() {
    expect_allow("c1", r#"cat f | bash -O extglob script.sh"#);
}

#[test]
fn control_cat_pipe_bash_rcfile_script_allow() {
    expect_allow("c2", r#"cat f | bash --rcfile f script.sh"#);
}

#[test]
fn control_cat_pipe_bash_o_pipefail_script_allow() {
    expect_allow("c3", r#"cat f | bash -o pipefail script.sh"#);
}
