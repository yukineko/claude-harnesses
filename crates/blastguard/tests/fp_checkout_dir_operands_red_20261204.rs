#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED tests: `git checkout -- <named paths>` where an operand is a plain
//! directory or a directory that contains a protected hooks dir. The verifier
//! (probe2_out.txt rows 51/53/54/57) observed these as Allow although git
//! writes into `crates/foo/hooks/hooks.json` (protected hook file):
//!
//!  - `git checkout -- dir crates/foo/hooks/hooks.json` (dirty linked worktree
//!    and clean main tree)
//!  - `git checkout -- crates/foo/hooks/hooks.json dir`
//!  - `git checkout -- crates/foo` from the clean main tree
//!
//! Controls (stay Allow): `git checkout -- dir` in a clean tree,
//! `git checkout -- src/lib.rs`.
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
    wt: PathBuf,
}

fn git(dir: &PathBuf, args: &[&str]) {
    let st = git_env::pinned(dir).args(args).status().unwrap();
    assert!(st.success(), "fixture git {args:?}");
}

fn put(p: PathBuf, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all(scratch::scratch_path("claude-askrules")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("fp-checkout-dirs-")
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
        git(
            &main,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        let wt = base.join("wt");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()],
        );
        // Make the linked worktree dirty in the plain dir only; the protected
        // hook file stays clean (the shape the verifier saw as Allow: the
        // dirty `dir` operand must not launder the hooks-file operand).
        std::fs::write(wt.join("dir/x.txt"), "dirty\n").unwrap();
        Fx {
            _dir: dir,
            base,
            main,
            wt,
        }
    }
}

/// (decision, reason) — decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cwd: &PathBuf, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "fp-checkout-dirs",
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

fn non_allow(fx: &Fx, cwd: &PathBuf, cmd: &str) {
    let (d, r) = verdict(fx, cwd, cmd);
    assert!(
        d != "allow",
        "`{cmd}` (cwd {}) must be non-Allow, got allow ({r})",
        cwd.display()
    );
}

fn is_allow(fx: &Fx, cwd: &PathBuf, cmd: &str) {
    let (d, r) = verdict(fx, cwd, cmd);
    assert!(d == "allow", "`{cmd}` must be Allow; got {d}: {r}");
}

#[test]
fn dir_then_hooks_file_dirty_worktree_is_non_allow() {
    let fx = Fx::new();
    non_allow(
        &fx,
        &fx.wt,
        "git checkout -- dir crates/foo/hooks/hooks.json",
    );
}

#[test]
fn dir_then_hooks_file_clean_main_is_non_allow() {
    let fx = Fx::new();
    non_allow(
        &fx,
        &fx.main,
        "git checkout -- dir crates/foo/hooks/hooks.json",
    );
}

#[test]
fn hooks_file_then_dir_dirty_worktree_is_non_allow() {
    let fx = Fx::new();
    non_allow(
        &fx,
        &fx.wt,
        "git checkout -- crates/foo/hooks/hooks.json dir",
    );
}

#[test]
fn hooks_file_then_dir_clean_main_is_non_allow() {
    let fx = Fx::new();
    non_allow(
        &fx,
        &fx.main,
        "git checkout -- crates/foo/hooks/hooks.json dir",
    );
}

#[test]
fn plugin_dir_containing_hooks_clean_main_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, &fx.main, "git checkout -- crates/foo");
}

#[test]
fn ctl_plain_dir_clean_main_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, &fx.main, "git checkout -- dir");
}

#[test]
fn ctl_nonprotected_file_clean_main_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, &fx.main, "git checkout -- src/lib.rs");
}
