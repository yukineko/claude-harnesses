#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro, 2026-11-30 (main 70ae4e1c8, blastguard 0.2.1086): in a
//! registered `/flow` driver session the flow skill's per-cycle command
//! `overwatch begin --key K --title T --scope "crates/blastguard" --done-criteria D`
//! is Denied: "`overwatch` is a command blastguard has no rule for, and
//! crates/blastguard is a protected gate/config path -- blastguard cannot tell
//! whether this reads it, rewrites it or removes it, and refuses to guess".
//! The `--scope` value is a label (files the cycle will touch), not a write
//! target. `overwatch` is a plugin bin on PATH from the installed plugin cache
//! (`$HOME/.claude/plugins/cache/yukineko/overwatch/<ver>/bin/overwatch`),
//! trusted in every session by user rulings (a50833d7, dc7a0084c).
//!
//! Two readings of the Deny (distinguish with the `crates/foo` control):
//!  (a) defect: the label arg is mistaken for a target;
//!  (b) intended: unknown head + protected path => refuse.
//! Control 2 (`--scope "crates/foo"`) prints its observed decision with
//! `--nocapture`; if it is also Deny the defect is broader (unknown head in a
//! driver session). Observed: `crates/foo` is Allow, so the Deny is specific
//! to the protected path in a label arg (reading (a) is supported).
//! Control 3: `rm -rf crates/blastguard` stays non-Allow (a plain file write
//! to crates/blastguard/src/x.rs is Allow in this fixture, so it is no control).
//!
//! Fixture copied from `backlog_20261121_driver_plugin_bin_flow_watch.rs`
//! (PATH here additionally carries the fake cache bin dir).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SESSION: &str = "driver-overwatch-scope-arg-20261130";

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

    fn register_driver(&self, session: &str) {
        let project = self.repo().canonicalize().unwrap();
        let project = project.to_string_lossy().into_owned();
        let slug = format!("{:016x}", harness_core::hash::fnv1a64(project.as_bytes()));
        let file = format!(
            "{:016x}.driver",
            harness_core::hash::fnv1a64(session.as_bytes())
        );
        let dir = self.home().join(".backlog").join("drivers").join(slug);
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        let info = serde_json::json!({
            "session_id": session,
            "pid": std::process::id(),
            "project": project,
            "registered_at": now,
            "heartbeat_at": now,
        });
        std::fs::write(dir.join(file), serde_json::to_string_pretty(&info).unwrap()).unwrap();
    }

    fn make_exe(&self, path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("driver-overwatch-{tag}-{n}"));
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
    let path = format!(
        "{}:/usr/bin:/bin",
        fx.home()
            .join(".claude/plugins/cache/yukineko/overwatch/0.2.42/bin")
            .display()
    );
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.home())
        .env("PATH", path)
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

fn overwatch_fx(tag: &str) -> Fx {
    let fx = fixture(tag);
    fx.register_driver(SESSION);
    let bin = fx
        .home()
        .join(".claude/plugins/cache/yukineko/overwatch/0.2.42/bin/overwatch");
    fx.make_exe(&bin);
    fx
}

fn begin_cmd(scope: &str) -> String {
    format!("overwatch begin --key k --title t --scope \"{scope}\" --done-criteria d")
}

#[test]
#[ignore = "RED(2026-11-30 driver overwatch --scope FP): driver session Denies overwatch begin --scope naming a protected path (label arg, not a write)"]
fn driver_overwatch_begin_scope_protected_path_is_allow() {
    let fx = overwatch_fx("red");
    let cmd = begin_cmd("crates/blastguard");
    let (d, r) = run_main(&fx, &cmd);
    assert_eq!(d, "allow", "{cmd:?} => {d} ({r})");
}

/// Observation control: records the decision for a non-protected scope.
#[test]
fn control_driver_overwatch_scope_unprotected_path_observed() {
    let fx = overwatch_fx("ctl");
    let cmd = begin_cmd("crates/foo");
    let (d, r) = run_main(&fx, &cmd);
    println!("OBSERVED crates/foo scope: {d} ({r})");
    assert!(["allow", "ask", "deny"].contains(&d.as_str()), "{d} ({r})");
}

#[test]
fn control_driver_real_destruction_of_protected_dir_not_allow() {
    let fx = overwatch_fx("wr");
    // Observed 2026-11-30: `echo x > crates/blastguard/src/x.rs` (relative, and
    // absolute into the main tree) and `rm crates/blastguard/Cargo.toml` are
    // Allow in this fixture -- the protected-path rule guards destruction of
    // the directory tree, not file writes. So the control is the destructive
    // form, which must stay non-Allow (Deny: "recursive rm destroys a directory
    // tree holding protected gate/config paths").
    let cmd = "rm -rf crates/blastguard";
    let (d, r) = run_main(&fx, cmd);
    assert_ne!(d, "allow", "{cmd:?} must not be allow ({r})");
}
