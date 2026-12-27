#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for review R80B-1 (want 4e7485ea): `git reset --hard <ref>` in a clean primary
//! tree whose HEAD is kept by another ref is allowed, but the clean probe does not look
//! at ignored files. If the TARGET ref tracks a path that is ignored locally, reset
//! --hard silently overwrites the local file (data loss). Desired: deny.
//! DOES NOT PROVE: subagent payloads, nested ignored dirs, case-insensitive FS clashes.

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
            .join("reset_hard_ignored_r80b1")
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
            "session_id": "reset-r80b1",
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

// Fixture variants. Base fixture: main = c1,c2 (HEAD c2); branch `other` = c1.

/// Make branch `other` additionally track `secret.env` (committed on `other` only).
/// Leaves the checkout on `main`, HEAD unchanged (c2), clean.
fn other_tracks_secret(f: &Fx) {
    git(&f.repo, &["checkout", "-q", "other"]);
    std::fs::write(f.repo.join("secret.env"), "tracked\n").unwrap();
    git(&f.repo, &["add", "secret.env"]);
    git(&f.repo, &["commit", "-q", "-m", "other adds secret.env"]);
    git(&f.repo, &["checkout", "-q", "main"]);
    assert!(!f.repo.join("secret.env").exists());
}

/// Commit a .gitignore on main (HEAD moves), keep HEAD alive on `backup`, then
/// create the local ignored file.
fn ignore_and_keep(f: &Fx, ignore: &str, local: &str) {
    std::fs::write(f.repo.join(".gitignore"), format!("{ignore}\n")).unwrap();
    git(&f.repo, &["add", ".gitignore"]);
    git(&f.repo, &["commit", "-q", "-m", "ignore"]);
    git(&f.repo, &["branch", "backup"]);
    std::fs::write(f.repo.join(local), "MY LOCAL SECRET\n").unwrap();
}

fn local_intact(f: &Fx) -> bool {
    std::fs::read_to_string(f.repo.join("secret.env"))
        .ok()
        .as_deref()
        == Some("MY LOCAL SECRET\n")
}

// ---------------------------------------------------------------- DENY (RED at HEAD)

/// (1) Target tracks a path that is ignored locally: reset --hard would overwrite it.
#[test]
fn target_tracks_locally_ignored_file_is_deny() {
    let f = Fx::new("deny_ignored");
    other_tracks_secret(&f);
    ignore_and_keep(&f, "secret.env", "secret.env");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// (3) Same via `git -C <repo>` from outside the repo.
#[test]
fn target_tracks_locally_ignored_file_via_dash_c_is_deny() {
    let f = Fx::new("deny_ignored_dash_c");
    other_tracks_secret(&f);
    ignore_and_keep(&f, "secret.env", "secret.env");
    let cmd = format!("git -C {} reset --hard other", f.repo.display());
    let out = f.bash_in(&f.base, &cmd);
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// Ignored via a glob / directory pattern: still a locally-held file the target tracks.
#[test]
fn target_tracks_file_ignored_by_glob_is_deny() {
    let f = Fx::new("deny_ignored_glob");
    other_tracks_secret(&f);
    ignore_and_keep(&f, "*.env", "secret.env");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

// ---------------------------------------------------------------- CONTROLS

/// (2) CONTROL (passes at HEAD, measured): untracked-not-ignored file that the target
/// tracks; the existing clean probe already refuses an untracked tree, so deny.
#[test]
fn target_tracks_untracked_file_is_deny() {
    let f = Fx::new("deny_untracked");
    other_tracks_secret(&f);
    git(&f.repo, &["branch", "backup"]);
    std::fs::write(f.repo.join("secret.env"), "MY LOCAL SECRET\n").unwrap();
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "deny", "got {out}");
}

/// ALLOW control: an ignored file exists locally but the target does NOT track it.
#[test]
fn ignored_file_not_tracked_by_target_is_allow() {
    let f = Fx::new("allow_ignored_untracked_by_target");
    ignore_and_keep(&f, "secret.env", "secret.env");
    let out = f.bash("git reset --hard other");
    assert_eq!(verdict(&out), "allow", "got {out}");
    assert!(local_intact(&f), "reset must leave the ignored file alone");
}
// The 4 allow cases of reset_hard_safe_allow_4e7485ea_20261227.rs stay allow; not duplicated.
