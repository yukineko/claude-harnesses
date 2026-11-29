#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for the user ruling 2026-11-30 (verbatim):
//! 「新しい版が必要なら常に Allowもルール化されること。別に古い版の実装も許可されていい」.
//!
//! Executing a deployed plugin binary from the plugin cache,
//! `$HOME/.claude/plugins/cache/yukineko/<plugin>/<version>/bin/<name>`, is
//! Allow in EVERY session — NOT only a registered `/flow` driver session
//! (today's trust lives in `SafeRoots::driver_trusts_program`,
//! crates/blastguard/src/scope.rs) — whether `<version>` is the newest, newer
//! than PATH's, or older. No driver registration is made anywhere in this file.
//!
//! Allow cases: A1 newest version by absolute path; A2 an older version; A3
//! the `~` spelling. Controls (must NOT be Allow): C1 a look-alike dir outside
//! the cache (`cachex`); C2 a cache bin chained with a destructive `rm -rf` of
//! a real non-destroyable dir; C3 a `..` escape out of the cache bin dir; C4 a
//! non-literal version component (`$V`).
//!
//! DOES NOT PROVE: other plugin names / owners, symlinked cache entries, the
//! reason text, that controls are Deny rather than Ask, `installed_plugins.json`
//! interaction (the fixture writes none; the existing code does not read it).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SESSION: &str = "plugin-cache-bin-any-version-20261130";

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
    fn wt(&self) -> PathBuf {
        self.base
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
            "fixture git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    /// `$HOME/.claude/plugins/<rel>` (real executable stub).
    fn stub(&self, rel: &str) -> PathBuf {
        let path = self.home().join(".claude").join("plugins").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        path
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("cache-anyver-{tag}-{n}"));
    let _ = std::fs::remove_dir_all(&base);
    for d in [
        base.join("home"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base };
    let repo = fx.repo();
    std::fs::write(repo.join("README"), "x\n").unwrap();
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt();
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    for v in ["0.3.170", "0.3.168"] {
        fx.stub(&format!("cache/yukineko/backlog/{v}/bin/backlog"));
    }
    // look-alike outside the cache, and an evil target for the `..` escape
    fx.stub("cachex/yukineko/backlog/0.3.170/bin/backlog");
    fx.stub("evil");
    // a real, non-empty, non-destroyable dir
    let real = fx.home().join("real-dir-with-files");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("keep.txt"), "precious\n").unwrap();
    fx
}

fn run_main(fx: &Fx, command: &str) -> (String, String) {
    let cwd = fx.wt();
    let p = serde_json::json!({
        "session_id": SESSION,
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.home())
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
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

fn assert_allow(tag: &str, command: impl FnOnce(&Fx) -> String) {
    let fx = fixture(tag);
    let c = command(&fx);
    let (d, why) = run_main(&fx, &c);
    assert_eq!(d, "allow", "{c:?} -> {d}: {why}");
}

fn assert_not_allow(tag: &str, command: impl FnOnce(&Fx) -> String) {
    let fx = fixture(tag);
    let c = command(&fx);
    let (d, why) = run_main(&fx, &c);
    assert_ne!(d, "allow", "control {c:?} must not be allow, got {d}: {why}");
}

fn cache(fx: &Fx, v: &str) -> String {
    format!(
        "{}/.claude/plugins/cache/yukineko/backlog/{v}/bin/backlog",
        fx.home().canonicalize().unwrap().display()
    )
}

#[test]
#[ignore = "RED: cache bins are Allow only in a registered /flow driver session today (scope.rs driver_trusts_program); user ruling 2026-11-30 wants every session"]
fn a1_newest_version_absolute_allow() {
    assert_allow("a1", |fx| format!("{} sync", cache(fx, "0.3.170")));
}

#[test]
#[ignore = "RED: cache bins are Allow only in a registered /flow driver session today (scope.rs driver_trusts_program); user ruling 2026-11-30 wants every session"]
fn a2_older_version_allow() {
    assert_allow("a2", |fx| format!("{} list", cache(fx, "0.3.168")));
}

#[test]
#[ignore = "RED: cache bins are Allow only in a registered /flow driver session today (scope.rs driver_trusts_program); user ruling 2026-11-30 wants every session"]
fn a3_tilde_spelling_allow() {
    assert_allow("a3", |_| {
        "~/.claude/plugins/cache/yukineko/backlog/0.3.170/bin/backlog sync".to_string()
    });
}

#[test]
fn c1_lookalike_outside_cache_not_allow() {
    assert_not_allow("c1", |fx| {
        format!(
            "{}/.claude/plugins/cachex/yukineko/backlog/0.3.170/bin/backlog",
            fx.home().canonicalize().unwrap().display()
        )
    });
}

#[test]
fn c2_cache_bin_then_destructive_rm_not_allow() {
    assert_not_allow("c2", |fx| {
        format!(
            "{} ; rm -rf {}/real-dir-with-files",
            cache(fx, "0.3.170"),
            fx.home().canonicalize().unwrap().display()
        )
    });
}

#[test]
fn c3_dotdot_escape_not_allow() {
    assert_not_allow("c3", |fx| {
        format!("{}/../../../../../evil", {
            let c = cache(fx, "0.3.170");
            c.trim_end_matches("/backlog").to_string()
        })
    });
}

#[test]
fn c4_nonliteral_version_not_allow() {
    assert_not_allow("c4", |fx| {
        format!(
            "{}/.claude/plugins/cache/yukineko/backlog/$V/bin/backlog",
            fx.home().canonicalize().unwrap().display()
        )
    });
}
