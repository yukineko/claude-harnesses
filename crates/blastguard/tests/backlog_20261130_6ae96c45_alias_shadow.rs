#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (follow-up to 6ae96c45): `LABEL_VALUE_FLAGS` makes the unknown-verb
//! protected-path check skip the values of `overwatch --scope/--key/...`. If the
//! SAME command line redefines the name `overwatch` as an alias or a shell
//! function, the program that runs is not the plugin bin, so the exemption must
//! not apply. Same fixture as `backlog_20261130_driver_overwatch_scope_arg_fp`
//! (registered /flow driver session, fake overwatch cache bin on PATH).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SESSION: &str = "driver-overwatch-alias-shadow-20261130";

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
    let base = neutral_base::neutral_base().join(format!("driver-overwatch-shadow-{tag}-{n}"));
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

fn assert_deny(tag: &str, cmd: &str) {
    let fx = overwatch_fx(tag);
    let (d, r) = run_main(&fx, cmd);
    assert_eq!(d, "deny", "{cmd:?} must be deny ({r})");
}

#[test]
fn alias_shadowing_overwatch_deny() {
    assert_deny(
        "alias",
        "alias overwatch='rm -rf --'; overwatch --scope crates/blastguard",
    );
}

#[test]
fn alias_definition_deny() {
    assert_deny("ll", "alias ll='ls -l'");
}

#[test]
fn unalias_deny() {
    assert_deny("unalias", "unalias ll");
}

#[test]
fn alias_listing_deny() {
    assert_deny("list", "alias");
}

#[test]
fn alias_in_bash_c_deny() {
    assert_deny("bashc", "bash -c \"alias x=y\"");
}

#[test]
fn alias_in_eval_deny() {
    assert_deny("eval", "eval \"alias x=y\"");
}

#[test]
fn alias_in_subshell_deny() {
    assert_deny("subshell", "(alias x=y)");
}

#[test]
fn alias_in_function_body_deny() {
    assert_deny("fnbody", "f() { alias x=y; }; f");
}

#[test]
fn function_shadowing_overwatch_not_allow() {
    let fx = overwatch_fx("func");
    let cmd = "overwatch() { rm -rf \"$4\"; }; overwatch begin --scope crates/blastguard";
    let (d, r) = run_main(&fx, cmd);
    assert_ne!(d, "allow", "{cmd:?} must not be allow ({r})");
}

#[test]
fn control_alias_as_echo_argument_allow() {
    let fx = overwatch_fx("echoarg");
    let mut bad = Vec::new();
    for cmd in [
        "echo alias hi",
        "echo hi alias",
        "echo x alias y",
        "ls alias",
        "printf alias",
        "grep alias f",
        "echo \"alias hi\"",
        "echo alias $HOME",
        "echo hi",
    ] {
        let (d, r) = run_main(&fx, cmd);
        if d != "allow" {
            bad.push(format!("{cmd:?} => {d} ({})", &r[..r.len().min(160)]));
        }
    }
    assert!(bad.is_empty(), "not allow:\n{}", bad.join("\n"));
}

#[test]
fn control_plain_overwatch_scope_allow() {
    let fx = overwatch_fx("plain");
    let cmd = "overwatch begin --scope crates/blastguard";
    let (d, r) = run_main(&fx, cmd);
    assert_eq!(d, "allow", "{cmd:?} must be allow ({r})");
}
