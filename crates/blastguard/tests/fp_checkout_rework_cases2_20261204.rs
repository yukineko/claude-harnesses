#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Second batch of rework cases for `git checkout/restore <named files>`
//! (test-only; real temp git repos and the real hook binary, same fixture
//! style as `fp_checkout_rework_cases_20261204.rs`). The verifier observed
//! these as Allow although git writes into a protected hooks dir or the repo
//! cannot be determined:
//!
//!  1 `git restore -W -S <hooks file>` == `cp` verdict, and non-Allow
//!  2 `git restore -smain <hooks file>` (attached -s) non-Allow
//!  3 `git checkout -- hooks/gone.sh` (tracked, deleted from work tree)
//!  4 `git --git-dir=/missing checkout f`
//!  5 `git checkout -- crates/foo/hooks` (a directory) in a clean tree
//!  Controls (must stay Allow): `git restore -S src/lib.rs`,
//!  `git checkout -- src/lib.rs` (clean), `git checkout -- hooks/x`
//!  (untracked, absent).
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
    /// linked worktree root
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
            .prefix("fp-checkout-rework2-")
            .tempdir_in(scratch::scratch_path("claude-askrules"))
            .unwrap();
        let base = dir.path().to_path_buf();
        put(base.join("home/.claude/settings.json"), "{}");
        let main = base.join("main");
        put(main.join("crates/foo/hooks/hooks.json"), "{}\n");
        put(main.join("crates/foo/hooks/gone.sh"), "echo gone\n");
        put(main.join("crates/foo/.claude-plugin/plugin.json"), "{}\n");
        put(main.join("crates/foo/src/lib.rs"), "l\n");
        put(main.join("crates/foo/src.txt"), "s\n");
        put(main.join("src.txt"), "s\n");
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
        assert!(
            wt.join("crates/foo/hooks/gone.sh").is_file(),
            "fixture: linked worktree"
        );
        Fx {
            _dir: dir,
            base,
            wt,
        }
    }
    fn foo(&self) -> PathBuf {
        self.wt.join("crates/foo")
    }
    fn root(&self) -> PathBuf {
        self.wt.clone()
    }
}

/// (decision, reason) — decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cwd: &PathBuf, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "fp-checkout-rework2",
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

/// verdict kind of `cmd` equals that of `cp_cmd` in the same cwd, and is non-Allow.
fn same_kind_as_cp_non_allow(fx: &Fx, cwd: &PathBuf, cmd: &str, cp_cmd: &str) {
    let (dc, rc) = verdict(fx, cwd, cmd);
    let (dp, rp) = verdict(fx, cwd, cp_cmd);
    assert_eq!(
        dc,
        dp,
        "`{cmd}` -> {dc} ({rc}) but `{cp_cmd}` -> {dp} ({rp}) in cwd {}",
        cwd.display()
    );
    assert!(dc != "allow", "`{cmd}` must be non-Allow, got allow");
}

// ---- 1 ----------------------------------------------------------------------

#[test]
fn k1a_restore_w_s_relative_eq_cp_non_allow() {
    let fx = Fx::new();
    same_kind_as_cp_non_allow(
        &fx,
        &fx.foo(),
        "git restore -W -S hooks/hooks.json",
        "cp src.txt hooks/hooks.json",
    );
}

#[test]
fn k1b_restore_w_s_from_root_path_eq_cp_non_allow() {
    let fx = Fx::new();
    same_kind_as_cp_non_allow(
        &fx,
        &fx.foo(),
        "git restore -W -S crates/foo/hooks/hooks.json",
        "cp src.txt crates/foo/hooks/hooks.json",
    );
}

// ---- 2 ----------------------------------------------------------------------

#[test]
fn k2_restore_attached_short_source_is_non_allow() {
    let fx = Fx::new();
    non_allow(
        &fx,
        &fx.foo(),
        "git restore -smain crates/foo/hooks/hooks.json",
    );
}

// ---- 3 ----------------------------------------------------------------------

#[test]
fn k3_checkout_deleted_tracked_hooks_file_is_non_allow() {
    let fx = Fx::new();
    std::fs::remove_file(fx.foo().join("hooks/gone.sh")).unwrap();
    non_allow(&fx, &fx.foo(), "git checkout -- hooks/gone.sh");
}

// ---- 4 ----------------------------------------------------------------------

#[test]
fn k4_git_dir_flag_missing_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, &fx.foo(), "git --git-dir=/missing checkout f");
}

// ---- 5 ----------------------------------------------------------------------

#[test]
fn k5_checkout_hooks_directory_clean_tree_is_non_allow() {
    let fx = Fx::new();
    non_allow(&fx, &fx.root(), "git checkout -- crates/foo/hooks");
}

// ---- controls ---------------------------------------------------------------

#[test]
fn ctl_restore_staged_only_nonprotected_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, &fx.foo(), "git restore -S src/lib.rs");
}

#[test]
fn ctl_checkout_clean_nonprotected_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, &fx.foo(), "git checkout -- src/lib.rs");
}

#[test]
fn ctl_checkout_untracked_absent_hooks_x_is_allow() {
    let fx = Fx::new();
    is_allow(&fx, &fx.foo(), "git checkout -- hooks/x");
}
