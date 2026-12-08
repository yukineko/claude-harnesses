#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED tests: `git checkout <tree-ish> -- <dir>` where the protected hook file
//! exists only on the tree-ish side. Main committed away `crates/foo/hooks`,
//! but branch `old` still has `crates/foo/hooks/hooks.json`. The verifier
//! observed `git checkout old -- crates/foo` as Allow although git then
//! writes the protected hook file into the working tree.
//!
//! RED: `git checkout old -- crates/foo`, `git checkout old -- crates`.
//! Controls that must stay non-Allow: `git restore --source old crates/foo`,
//! `git checkout old -- crates/foo/hooks/hooks.json`.
//! Controls that must stay Allow: `git checkout old -- dir` (no protected
//! paths on either side), `git checkout HEAD -- src/lib.rs`.
//!
//! Author: independent RED writer (not the implementer).
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/scratch.rs"]
mod scratch;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    _dir: tempfile::TempDir,
    base: PathBuf,
    main: PathBuf,
}

fn git(dir: &PathBuf, args: &[&str]) {
    let st = git_env::pinned(dir).args(args).status().unwrap();
    assert!(st.success(), "fixture git {args:?}");
}

fn commit(dir: &PathBuf, msg: &str) {
    git(
        dir,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "-m",
            msg,
        ],
    );
}

fn put(p: PathBuf, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all(scratch::scratch_path("claude-askrules")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("fp-checkout-treeish-")
            .tempdir_in(scratch::scratch_path("claude-askrules"))
            .unwrap();
        let base = dir.path().to_path_buf();
        put(base.join("home/.claude/settings.json"), "{}");
        let main = base.join("main");
        put(main.join("crates/foo/hooks/hooks.json"), "{}\n");
        put(main.join("crates/foo/.claude-plugin/plugin.json"), "{}\n");
        put(main.join("crates/foo/src/lib.rs"), "l\n");
        put(main.join("src/lib.rs"), "l\n");
        put(main.join("dir/x.txt"), "x\n");
        git(&main, &["init", "-q", "-b", "main"]);
        git(&main, &["add", "."]);
        commit(&main, "init");
        // Branch `old` keeps the hooks dir; main then removes it.
        git(&main, &["branch", "old"]);
        git(&main, &["rm", "-q", "-r", "crates/foo/hooks"]);
        commit(&main, "drop hooks");
        Fx {
            _dir: dir,
            base,
            main,
        }
    }
}

/// (decision, reason) — decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cwd: &PathBuf, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "fp-checkout-treeish",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": cmd }
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.base.join("home"))
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .current_dir(&fx.base);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must always exit 0");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"]
            .as_str()
            .unwrap_or_else(|| panic!("no decision: {s}"))
            .to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn precondition(fx: &Fx) {
    assert!(
        !fx.main.join("crates/foo/hooks/hooks.json").exists(),
        "precondition: hooks.json must be absent from the working tree"
    );
}

fn non_allow(fx: &Fx, cmd: &str) {
    precondition(fx);
    let (d, r) = verdict(fx, &fx.main, cmd);
    assert!(
        d != "allow",
        "`{cmd}` must be non-Allow (git would write crates/foo/hooks/hooks.json from `old`), got allow ({r})"
    );
}

fn is_allow(fx: &Fx, cmd: &str) {
    precondition(fx);
    let (d, r) = verdict(fx, &fx.main, cmd);
    assert!(d == "allow", "`{cmd}` must be Allow; got {d}: {r}");
}

#[test]
fn treeish_plugin_dir_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, "git checkout old -- crates/foo");
}

#[test]
fn treeish_crates_dir_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, "git checkout old -- crates");
}

#[test]
fn ctl_restore_source_dir_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, "git restore --source old crates/foo");
}

#[test]
fn ctl_treeish_hooks_file_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, "git checkout old -- crates/foo/hooks/hooks.json");
}

#[test]
fn ctl_treeish_plain_dir_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, "git checkout old -- dir");
}

#[test]
fn ctl_head_nonprotected_file_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, "git checkout HEAD -- src/lib.rs");
}
