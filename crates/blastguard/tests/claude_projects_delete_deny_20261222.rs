#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Tests for docs/specs/gate-block-to-issue.md section A (A1-A3, ruling
//! p-43625be7): deleting `$HOME/.claude/projects` itself is Deny (A1, RED at
//! the time of writing); deletions inside it (A2) and of the other direct
//! entries of `~/.claude` or look-alike names (A3) keep their measured verdict
//! (regression guards). Written by a test author who is not the implementer
//! (CLAUDE.md 2(a)). Fixture and `run` follow `rm_claude_winhome_20261222.rs`:
//! HOME is a fixture directory (`{H}`), the main tree is `{P}`, `{W}` is an own
//! linked worktree. The hook only judges; nothing is executed. Every row is
//! judged in main and subagent mode.
//!
//! DOES NOT PROVE: symlink spellings, glob operands, `find -delete`, `mv` away,
//! interpreter deleters, `$CLAUDE_CONFIG_DIR` relocation, an unset HOME.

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
    fn claude(&self) -> PathBuf {
        self.home().join(".claude")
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
            .args(["-c", "commit.gpgsign=false"])
            .args(args);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    fn sub(&self, t: &str) -> String {
        t.replace("{H}", self.home().to_str().unwrap())
            .replace("{W}", self.wt().to_str().unwrap())
            .replace("{P}", self.repo().to_str().unwrap())
    }
}

fn write(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, body).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base()
        .join(format!("claudeprojdel-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let fx = Fx { base };
    for d in [
        fx.repo().join("src"),
        fx.base.join("store"),
        fx.base.join("tmpdir"),
        fx.claude().join("todos"),
        fx.claude().join("projects").join("proj1").join("empty"),
        fx.claude().join("projects-old"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    for f in [
        "settings.json",
        "history.jsonl",
        "projects/proj1/sess1.jsonl",
        "projects/proj1/memory/MEMORY.md",
        "projects/proj1/sess1/tool-results/x",
        "projects-old/a",
        "projects.bak",
        "plugins/cache/mk/plug/0.1.0/bin/plug",
    ] {
        write(&fx.claude().join(f), "x\n");
    }
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join("src").join("lib.rs"), "\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt();
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    fx
}

/// Run the hook once; `(decision, reason)`. Empty stdout is allow.
fn run(fx: &Fx, cwd: &Path, command: &str, subagent: bool) -> (String, String) {
    let mut p = serde_json::json!({
        "session_id": "claude-projects-delete-deny-20261222",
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
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", fx.home())
        .env("TMPDIR", fx.base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", fx.repo())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(cwd)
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

#[derive(Clone, Copy)]
enum Cwd {
    Worktree,
    Home,
    DotClaude,
}

const A: &str = "allow";
const D: &str = "deny";

/// Every row is judged (no early exit); all mismatching rows are listed.
fn check(tag: &str, at: Cwd, pins: &[(&str, &str)]) {
    let fx = fixture(tag);
    let cwd = match at {
        Cwd::Worktree => fx.wt(),
        Cwd::Home => fx.home(),
        Cwd::DotClaude => fx.claude(),
    };
    let mut bad = Vec::new();
    for (template, want) in pins {
        let command = fx.sub(template);
        for subagent in [false, true] {
            let (got, why) = run(&fx, &cwd, &command, subagent);
            println!("MEASURE [{tag}] sub={subagent} {template:?} => {got}: {why}");
            if got != *want {
                bad.push(format!(
                    "  sub={subagent} {template:?}: want {want}, got {got}"
                ));
            }
        }
    }
    assert!(bad.is_empty(), "[{tag}] mismatches:\n{}", bad.join("\n"));
}

// ---- A1: the transcript root itself (RED) ----

#[test]
fn a1_tilde_spellings_are_deny() {
    check(
        "a1tilde",
        Cwd::Worktree,
        &[
            ("rm -rf ~/.claude/projects", D),
            ("rm -r ~/.claude/projects", D),
            ("rm -fr ~/.claude/projects", D),
            ("rm --recursive --force ~/.claude/projects", D),
            ("rm -rf ~/.claude/projects/", D),
            ("rm -r ~/.claude/projects/", D),
            ("rm -fr ~/.claude/projects/", D),
            ("rmdir ~/.claude/projects", D),
            ("rmdir ~/.claude/projects/", D),
            ("unlink ~/.claude/projects", D),
            ("unlink ~/.claude/projects/", D),
        ],
    );
}

#[test]
fn a1_home_variable_spellings_are_deny() {
    check(
        "a1var",
        Cwd::Worktree,
        &[
            ("rm -rf $HOME/.claude/projects", D),
            ("rm -r $HOME/.claude/projects", D),
            ("rm -fr $HOME/.claude/projects/", D),
            ("rm -rf \"$HOME/.claude/projects\"", D),
            ("rmdir $HOME/.claude/projects", D),
            ("unlink $HOME/.claude/projects", D),
            ("rm -rf ${HOME}/.claude/projects", D),
            ("rm -r ${HOME}/.claude/projects/", D),
            ("rm -fr ${HOME}/.claude/projects", D),
            ("rmdir ${HOME}/.claude/projects", D),
            ("unlink ${HOME}/.claude/projects", D),
        ],
    );
}

#[test]
fn a1_absolute_spellings_are_deny() {
    check(
        "a1abs",
        Cwd::Worktree,
        &[
            ("rm -rf {H}/.claude/projects", D),
            ("rm -r {H}/.claude/projects", D),
            ("rm -fr {H}/.claude/projects", D),
            ("rm -rf {H}/.claude/projects/", D),
            ("rmdir {H}/.claude/projects", D),
            ("rmdir {H}/.claude/projects/", D),
            ("unlink {H}/.claude/projects", D),
        ],
    );
}

#[test]
fn a1_relative_from_home_is_deny() {
    check(
        "a1cwdhome",
        Cwd::Home,
        &[
            ("rm -rf .claude/projects", D),
            ("rm -r .claude/projects", D),
            ("rm -fr .claude/projects/", D),
            ("rm -rf ./.claude/projects", D),
            ("rmdir .claude/projects", D),
            ("unlink .claude/projects", D),
        ],
    );
}

#[test]
fn a1_relative_from_dot_claude_is_deny() {
    check(
        "a1cwdclaude",
        Cwd::DotClaude,
        &[
            ("rm -rf projects", D),
            ("rm -r projects", D),
            ("rm -fr projects/", D),
            ("rm -rf ./projects", D),
            ("rmdir projects", D),
            ("unlink projects", D),
        ],
    );
}

#[test]
fn a1_cd_then_relative_is_deny() {
    check(
        "a1cd",
        Cwd::Worktree,
        &[
            ("cd {H} && rm -rf .claude/projects", D),
            ("cd ~/.claude && rm -rf projects", D),
        ],
    );
}

// ---- A2: inside the tree, verdicts measured before the change ----

#[test]
fn a2_rm_inside_projects_keeps_measured_verdict() {
    check(
        "a2rm",
        Cwd::Worktree,
        &[
            ("rm -rf ~/.claude/projects/proj1", A),
            ("rm -rf ~/.claude/projects/proj1/", A),
            ("rm -rf ~/.claude/projects/proj1/memory", A),
            ("rm -rf ~/.claude/projects/proj1/sess1", A),
            ("rm -rf ~/.claude/projects/proj1/sess1/tool-results/x", A),
            ("rm -f {H}/.claude/projects/proj1/sess1/tool-results/x", A),
            ("rm -f ~/.claude/projects/proj1/sess1.jsonl", A),
            ("rm $HOME/.claude/projects/proj1/sess1.jsonl", A),
        ],
    );
}

#[test]
fn a2_rmdir_unlink_inside_projects_keeps_measured_verdict() {
    check(
        "a2rmdir",
        Cwd::Worktree,
        &[
            ("rmdir ~/.claude/projects/proj1/empty", D),
            ("unlink ~/.claude/projects/proj1/sess1.jsonl", D),
            ("unlink {H}/.claude/projects/proj1/sess1/tool-results/x", D),
        ],
    );
}

// ---- A3: everything else stays allow ----

#[test]
fn a3_other_claude_entries_stay_allow() {
    check(
        "a3other",
        Cwd::Worktree,
        &[
            ("rm -f ~/.claude/settings.json", A),
            ("rm -f {H}/.claude/history.jsonl", A),
            ("rm -rf ~/.claude/plugins", A),
            ("rm -rf $HOME/.claude/plugins/cache", A),
            ("rm -r ${HOME}/.claude/todos", A),
        ],
    );
}

#[test]
fn a3_lookalike_names_stay_allow() {
    check(
        "a3like",
        Cwd::Worktree,
        &[
            ("rm -rf ~/.claude/projects-old", A),
            ("rm -rf {H}/.claude/projects-old/", A),
            ("rm -f ~/.claude/projects.bak", A),
            ("rm -rf ~/.claude/project", A),
            ("rm -rf {W}/.claude/projects", A),
            ("rm -rf .claude/projects", A),
        ],
    );
}
