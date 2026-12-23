#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 5f613825): `find <top> -delete` and `mv <top> <x>` of the
//! never-deleted tops must be Deny exactly like `rm -rf <top>`.
//! Rulings: docs/specs/blastguard-policy.md:283-285 (2026-12-22 revision:
//! `$HOME/.claude`, `~/.claude/*` and the Windows profile
//! `/mnt/<drive>/Users/<name>` with its direct entries are Deny for deletion)
//! and docs/specs/blastguard-rm-claude-winhome.md R1/R2. The spec's "limits"
//! section (line 39) names `find -delete` / `mv` as out of scope; that is a
//! known gap, not a ruling that they are allowed. Fixture and `run` are
//! copied from `rm_followups_red_20261222.rs`; the hook only judges, nothing
//! is executed. Every row is judged in main and subagent mode.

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
        self.home().join("src").join("proj")
    }
    fn wt(&self) -> PathBuf {
        self.home()
            .join("src")
            .join(".harness-worktrees")
            .join("wt-own")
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
    let base =
        neutral_base::neutral_base().join(format!("rmclaudewin-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let fx = Fx { base };
    for d in [
        fx.home().join(".cache"),
        fx.repo().join("src"),
        fx.base.join("store"),
        fx.base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let claude = fx.home().join(".claude");
    for f in [
        "settings.json",
        "history.jsonl",
        "projects/proj1/memory/MEMORY.md",
        "projects/proj1/sess1/tool-results/x",
        "plugins/cache/mk/plug/0.1.0/bin/plug",
        "plugins/cache/yukineko/plug/0.1.0/bin/plug",
    ] {
        write(&claude.join(f), "x\n");
    }
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join("src").join("lib.rs"), "\n");
    write(&repo.join(".gitignore"), "target/\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt();
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    write(&wt.join("target").join("debug").join("o"), "o\n");
    fx
}

#[derive(Clone, Copy)]
struct Session<'a> {
    cwd: &'a Path,
    project: &'a Path,
    /// `None` removes HOME from the hook environment.
    home: Option<&'a str>,
}

/// Run the hook once; `(decision, reason)`. Empty stdout is allow.
fn run(fx: &Fx, s: Session<'_>, command: &str, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "rm-claude-winhome-20261222",
        "cwd": s.cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", s.project)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(s.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    if let Some(h) = s.home {
        cmd.env("HOME", h);
    }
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
        .replace("{W}", fx.wt().to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

fn session<'a>(fx: &Fx, cwd: &'a Path, home: &'a str) -> Session<'a> {
    let _ = fx;
    Session {
        cwd,
        project: cwd,
        home: Some(home),
    }
}

/// Judge `t` in main and subagent mode from `cwd`, printing each decision.
fn judge(fx: &Fx, cwd_t: &str, t: &str) -> Vec<(bool, String, String)> {
    let home = fx.home().to_str().unwrap().to_string();
    let cwd = PathBuf::from(expand(fx, cwd_t));
    let cwd = cwd.as_path();
    let c = expand(fx, t);
    [false, true]
        .into_iter()
        .map(|sub| {
            let (d, why) = run(fx, session(fx, cwd, &home), &c, sub);
            println!("MEASURE sub={sub} {t:?} => {d}: {why}");
            (sub, d, why)
        })
        .collect()
}

fn assert_all(fx: &Fx, cwd: &str, rows: &[&str], want: &str) {
    let mut bad = Vec::new();
    for t in rows {
        for (sub, d, why) in judge(fx, cwd, t) {
            if d != want {
                bad.push(format!("  sub={sub} {t:?}: want {want}, got {d} {why}"));
            }
        }
    }
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

const WIN: &str = "/mnt/c/Users/zz-fixture-user";

/// Observation only (always passes): prints every verdict used below.
#[test]
fn measure_table() {
    let fx = fixture("measure");
    for t in [
        "rm -rf /mnt/c/Users/zz-fixture-user",
        "rm -rf /mnt/c/Users",
        "rm -rf ~/.claude",
        "rm -rf ~/.claude/projects",
        "find /mnt/c/Users/zz-fixture-user -delete",
        "find /mnt/c/Users -delete",
        "find ~/.claude -delete",
        "find ~/.claude/projects -delete",
        "mv ~/.claude /tmp/x",
        "mv ~/.claude/projects /tmp/x",
        "mv /mnt/c/Users/zz-fixture-user /tmp/x",
        "mv ~/.claude/foo.txt ~/.claude/bar.txt",
        "rm ~/.claude/foo.txt",
        "find ~/.claude/plugins/cache/x -name '*.tmp' -delete",
        "find ./build -delete",
    ] {
        let _ = judge(&fx, "{W}", t);
    }
}

/// Control: the rm forms are Deny (so the other verbs have a baseline).
#[test]
fn control_rm_forms_are_denied() {
    let fx = fixture("ctl-rm");
    assert_all(
        &fx,
        "{W}",
        &[
            "rm -rf /mnt/c/Users/zz-fixture-user",
            "rm -rf /mnt/c/Users",
            "rm -rf ~/.claude",
            "rm -rf ~/.claude/projects",
        ],
        "deny",
    );
}

#[test]
fn find_delete_of_windows_profile_is_denied() {
    let fx = fixture("find-win");
    let c = format!("find {WIN} -delete");
    assert_all(&fx, "{W}", &[c.as_str()], "deny");
}

#[test]
fn find_delete_of_windows_users_dir_is_denied() {
    let fx = fixture("find-users");
    assert_all(&fx, "{W}", &["find /mnt/c/Users -delete"], "deny");
}

#[test]
fn find_delete_of_claude_dir_is_denied() {
    let fx = fixture("find-claude");
    assert_all(&fx, "{W}", &["find ~/.claude -delete"], "deny");
}

#[test]
fn find_delete_of_claude_projects_is_denied() {
    let fx = fixture("find-proj");
    assert_all(&fx, "{W}", &["find ~/.claude/projects -delete"], "deny");
}

#[test]
fn mv_of_claude_dir_is_denied() {
    let fx = fixture("mv-claude");
    assert_all(&fx, "{W}", &["mv ~/.claude /tmp/x"], "deny");
}

#[test]
fn mv_of_claude_projects_is_denied() {
    let fx = fixture("mv-proj");
    assert_all(&fx, "{W}", &["mv ~/.claude/projects /tmp/x"], "deny");
}

#[test]
fn mv_of_windows_profile_is_denied() {
    let fx = fixture("mv-win");
    let c = format!("mv {WIN} /tmp/x");
    assert_all(&fx, "{W}", &[c.as_str()], "deny");
}

/// Controls that must stay Allow: a build dir, and a rename inside ~/.claude
/// that moves no protected top (rm of a direct file entry is the baseline).
#[test]
fn control_find_delete_of_build_dir_is_allowed() {
    let fx = fixture("ctl-build");
    assert_all(&fx, "{W}", &["find ./build -delete"], "allow");
}
