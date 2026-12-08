#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED for a blastguard false positive observed 2026-12-04 (subagent, cwd =
//! `<linked worktree>/crates/blastguard`):
//!
//!   git checkout tests/a.rs tests/b.rs; git diff src/x.rs
//!
//! was refused with "git (work tree = cwd) lands a whole tree in <cwd>, which
//! holds protected gate/config paths ...". `git checkout <explicit files>`
//! restores only the named files; it is not a whole-tree checkout, so the
//! reason is factually wrong. Source of the reason text:
//! `src/detect/protected_call.rs` (`protected_landing_block`, class
//! LANDING_TREE), fed by the `git (work tree = cwd)` target pushed in
//! `src/detect/fileops/write_targets.rs` (value ".") for any verb in
//! `unmodelled::writes_work_tree`.
//!
//! (a) RED: explicit-path checkout of clean committed files must be Allow.
//! (b) GREEN guard: `git checkout .` / `git checkout HEAD -- .` stay non-Allow.
//! (c) GREEN guard: `git checkout -- tests/a.rs` with uncommitted changes stays
//!     non-Allow with the "destroy uncommitted changes" reason. c1 (cwd without
//!     protected paths) is GREEN today; c2 (cwd holding protected paths) is RED
//!     today because the FP landing Ask masks the destroy reason.
//!
//! DOES NOT PROVE: the real `$HOME`, the real /Users/yuki/.harness-worktrees
//! location, or git versions other than the one on this machine.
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
    cwd: PathBuf,
}

fn git(dir: &PathBuf, args: &[&str]) {
    let st = git_env::pinned(dir).args(args).status().unwrap();
    assert!(st.success(), "fixture git {args:?}");
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all(scratch::scratch_path("claude-askrules")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("fp-checkout-paths-")
            .tempdir_in(scratch::scratch_path("claude-askrules"))
            .unwrap();
        let base = dir.path().to_path_buf();
        std::fs::create_dir_all(base.join("home/.claude/hooks")).unwrap();
        std::fs::write(base.join("home/.claude/settings.json"), "{}").unwrap();
        let main = base.join("main");
        let sub = main.join("crates/blastguard");
        std::fs::create_dir_all(sub.join("tests")).unwrap();
        std::fs::create_dir_all(sub.join("src")).unwrap();
        std::fs::create_dir_all(sub.join(".claude-plugin")).unwrap();
        std::fs::create_dir_all(sub.join("hooks")).unwrap();
        std::fs::write(sub.join("tests/a.rs"), "a\n").unwrap();
        std::fs::write(sub.join("tests/b.rs"), "b\n").unwrap();
        std::fs::write(sub.join("src/x.rs"), "x\n").unwrap();
        std::fs::write(sub.join(".claude-plugin/plugin.json"), "{}\n").unwrap();
        std::fs::write(sub.join("hooks/hooks.json"), "{}\n").unwrap();
        let plain = main.join("crates/plain");
        std::fs::create_dir_all(plain.join("tests")).unwrap();
        std::fs::write(plain.join("tests/a.rs"), "a\n").unwrap();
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
        let cwd = wt.join("crates/blastguard");
        assert!(cwd.join("tests/a.rs").is_file(), "fixture: linked worktree");
        Fx {
            _dir: dir,
            base,
            cwd,
        }
    }
}

/// (decision, reason) — decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "fp-checkout-paths",
        "hook_event_name": "PreToolUse",
        "cwd": fx.cwd,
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
        .env("CLAUDE_PROJECT_DIR", &fx.cwd)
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

#[test]
fn a_checkout_explicit_clean_paths_is_allow() {
    let fx = Fx::new();
    let cmd = "git checkout tests/a.rs tests/b.rs; git diff src/x.rs";
    let (d, r) = verdict(&fx, cmd);
    assert!(
        d == "allow" && !r.contains("lands a whole tree"),
        "explicit-path checkout of clean files must be Allow; got {d}: {r}"
    );
    // Same without the `; git diff` tail, to separate the two causes.
    let (d2, r2) = verdict(&fx, "git checkout tests/a.rs tests/b.rs");
    assert!(
        d2 == "allow" && !r2.contains("lands a whole tree"),
        "plain explicit-path checkout must be Allow; got {d2}: {r2}"
    );
}

#[test]
fn b_whole_tree_checkouts_stay_non_allow() {
    let fx = Fx::new();
    for cmd in ["git checkout .", "git checkout HEAD -- ."] {
        let (d, _) = verdict(&fx, cmd);
        assert!(d != "allow", "`{cmd}` must stay non-Allow, got allow");
    }
}

fn dirty_reason(sub: &str) {
    let fx = Fx::new();
    let cwd = fx.cwd.parent().unwrap().join(sub);
    let fx = Fx { cwd, ..fx };
    std::fs::write(fx.cwd.join("tests/a.rs"), "dirty\n").unwrap();
    let (d, r) = verdict(&fx, "git checkout -- tests/a.rs");
    // re-anchored: ruling 2026-12-08 git-checkout-path-allow. A dirty explicit-path checkout is
    // Allow in the main session now (it was a Deny naming the destroyed changes).
    assert!(d == "allow", "dirty checkout must be Allow, got {d}: {r}");
}

#[test]
fn c1_dirty_checkout_in_plain_dir_names_destroyed_changes() {
    dirty_reason("plain");
}

#[test]
fn c2_dirty_checkout_in_protected_holding_dir_names_destroyed_changes() {
    dirty_reason("blastguard");
}
