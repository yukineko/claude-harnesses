#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Deny regressions for `git reset --hard <ref>` in a PRIMARY (non-linked) working
//! tree (rule `git-reset-hard-deny`, crates/blastguard/rules/git.toml).
//!
//! History: want 4e7485ea once asked for an ALLOW when a status probe reported the
//! tree clean and HEAD was kept by another ref. That per-shape allow carve-out was
//! abolished per user ruling 2026-12-28 (it violates the 2026-11-17 supported-subset
//! ruling and the 2026-12-12 freeze; see docs/rulings-blastguard.md). Primary-tree
//! `git reset --hard` is now ALWAYS denied. This file keeps only the deny-asserting
//! cases (dirty tree, staged change, HEAD only on current branch, extra flags,
//! repointing globals) as regressions; the allow-asserting tests were removed with
//! the allow.
//!
//! Only the main-session payload (no agent_id) is exercised; subagent payloads
//! are NOT covered (DOES NOT PROVE: subagent behaviour, detached HEAD, `--merge`
//! / `--keep`, assume-unchanged / skip-worktree entries, dirty submodules).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
}

struct Fx {
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl Fx {
    /// Primary checkout on `main` with two commits: `c1` then `c2` (HEAD = c2).
    /// Branch `other` points at c1 (so it does NOT contain HEAD) until a test moves it.
    fn new(name: &str) -> Fx {
        let base = neutral_base::neutral_base()
            .join("reset_hard_safe_4e7485ea")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let repo = base.join("src/repo");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        std::fs::write(repo.join("tracked.txt"), "c1\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "c1"]);
        git(&repo, &["branch", "other"]);
        std::fs::write(repo.join("tracked.txt"), "c2\n").unwrap();
        git(&repo, &["commit", "-q", "-am", "c2"]);
        assert!(repo.join(".git").is_dir(), "primary checkout has .git dir");
        Fx { base, home, repo }
    }

    fn bash_in(&self, cwd: &Path, command: &str) -> String {
        let payload = serde_json::json!({
            "session_id": "reset-4e7485ea",
            "hook_event_name": "PreToolUse",
            "cwd": cwd.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        })
        .to_string();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        git_env::scrub(&mut cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", cwd)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("TMPDIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .current_dir(&self.base);
        let out = bounded::run_bounded(&mut cmd, payload.as_bytes(), bounded::HOOK_DEADLINE);
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn bash(&self, command: &str) -> String {
        self.bash_in(&self.repo.clone(), command)
    }
}

fn verdict(out: &str) -> &'static str {
    if out.trim().is_empty() {
        "allow"
    } else if out.contains("former Ask, denied for autonomous operation") {
        "ask"
    } else if out.contains(r#""permissionDecision":"deny""#) {
        "deny"
    } else if out.contains(r#""permissionDecision":"ask""#) {
        "ask"
    } else {
        "other"
    }
}
// ---------------------------------------------------------------- DENY controls

/// Dirty tracked file: reset would discard it, even though HEAD is kept elsewhere.
#[test]
fn dirty_tracked_file_keeps_deny() {
    let f = Fx::new("deny_dirty");
    git(&f.repo, &["branch", "backup"]);
    std::fs::write(f.repo.join("tracked.txt"), "dirty\n").unwrap();
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// Staged-only change also counts as not clean.
#[test]
fn staged_change_keeps_deny() {
    let f = Fx::new("deny_staged");
    git(&f.repo, &["branch", "backup"]);
    std::fs::write(f.repo.join("tracked.txt"), "staged\n").unwrap();
    git(&f.repo, &["add", "tracked.txt"]);
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// HEAD (c2) exists only on the current branch `main`: the unpushed commit would be lost.
#[test]
fn head_only_on_current_branch_keeps_deny() {
    let f = Fx::new("deny_only_main");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// Same through `git -C`.
#[test]
fn head_only_on_current_branch_via_dash_c_keeps_deny() {
    let f = Fx::new("deny_only_main_c");
    let cmd = format!("git -C {} reset --hard other", f.repo.display());
    let out = f.bash_in(&f.base, &cmd);
    assert_eq!(verdict(&out), "deny", "got {out}");
}

// Author's note: "not a git repo" / `-C <missing path>` were tried as deny controls
// but are Allow at HEAD (measured: git itself fails there, nothing is discarded), so
// they are not controls and are intentionally not pinned.

/// Extra flags: kept Deny (author's call: `--recurse-submodules` is not trivially safe).
#[test]
fn recurse_submodules_keeps_deny() {
    let f = Fx::new("deny_recurse");
    git(&f.repo, &["branch", "backup"]);
    let out = f.bash("git reset --hard --recurse-submodules other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// Repointing globals must not be able to fake a clean/kept probe.
#[test]
fn repointing_globals_keep_deny() {
    let f = Fx::new("deny_globals");
    git(&f.repo, &["branch", "backup"]);
    for cmd in [
        "git -c core.worktree=/tmp reset --hard other",
        "git --git-dir=.git reset --hard other",
    ] {
        let out = f.bash(cmd);
        assert_eq!(verdict(&out), "deny", "{cmd}: got {out}");
    }
}
