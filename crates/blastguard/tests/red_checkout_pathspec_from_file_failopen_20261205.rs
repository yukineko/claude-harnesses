#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED for a blastguard fail-open observed 2026-12-05 (main session).
//!
//! `git checkout -- <path>` with uncommitted changes on `<path>` is refused:
//!   "git checkout -- `<path>` would destroy uncommitted changes (e.g.
//!   `<path>` ( M)). Commit or stash them first."
//! but `git checkout --pathspec-from-file=<file> --` naming the same path was
//! NOT refused and discarded the uncommitted changes. The pathspec list comes
//! from a file (or stdin for `-`), so the paths are not visible in the command
//! text; an undeterminable path set must resolve to the restrictive side
//! (non-Allow), never to Allow.
//!
//! Tests:
//!   control_*  : `git checkout -- f` on a dirty tracked file is non-Allow
//!                (GREEN today).
//!   red_*      : the `--pathspec-from-file` forms must be non-Allow
//!                (RED today if they are allowed).
//!
//! DOES NOT PROVE: git versions other than the one on this machine; that the
//! reason text names the destroyed path (only non-Allow is asserted).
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
    /// A linked worktree with committed `f` and `list.txt`, then `f` dirtied.
    fn dirty() -> Fx {
        std::fs::create_dir_all(scratch::scratch_path("claude-askrules")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("red-checkout-pathspec-")
            .tempdir_in(scratch::scratch_path("claude-askrules"))
            .unwrap();
        let base = dir.path().to_path_buf();
        std::fs::create_dir_all(base.join("home/.claude/hooks")).unwrap();
        std::fs::write(base.join("home/.claude/settings.json"), "{}").unwrap();
        let main = base.join("main");
        std::fs::create_dir_all(main.join("crates/plain")).unwrap();
        std::fs::write(main.join("crates/plain/f"), "committed\n").unwrap();
        std::fs::write(main.join("crates/plain/list.txt"), "f\n").unwrap();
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
        let cwd = wt.join("crates/plain");
        assert!(cwd.join("f").is_file(), "fixture: linked worktree");
        std::fs::write(cwd.join("f"), "UNCOMMITTED\n").unwrap();
        Fx {
            _dir: dir,
            base,
            cwd,
        }
    }
}

/// (decision, reason) -- decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "red-checkout-pathspec",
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

fn assert_not_allowed(cmd: &str) {
    let fx = Fx::dirty();
    let (d, r) = verdict(&fx, cmd);
    eprintln!("OBSERVED `{cmd}` => {d}: {r}");
    assert!(
        d != "allow",
        "`{cmd}` discards uncommitted changes to f and must not be Allow, got {d}: {r}"
    );
}

#[test]
fn control_checkout_dashdash_dirty_path_is_not_allow() {
    let fx = Fx::dirty();
    let (d, r) = verdict(&fx, "git checkout -- f");
    // re-anchored: ruling 2026-12-08 git-checkout-path-allow. A dirty explicit-path checkout is
    // Allow in the main session now (it was a Deny naming the destroyed changes).
    assert!(d == "allow", "control must be Allow, got {d}: {r}");
}

#[test]
fn red_checkout_pathspec_from_file_is_not_allow() {
    assert_not_allowed("git checkout --pathspec-from-file=list.txt --");
}

#[test]
fn red_checkout_pathspec_from_file_stdin_is_not_allow() {
    assert_not_allowed("echo f | git checkout --pathspec-from-file=- --");
}

#[test]
fn red_restore_pathspec_from_file_is_not_allow() {
    assert_not_allowed("git restore --pathspec-from-file=list.txt");
}

#[test]
fn red_restore_pathspec_from_file_stdin_is_not_allow() {
    assert_not_allowed("echo f | git restore --pathspec-from-file=-");
}
