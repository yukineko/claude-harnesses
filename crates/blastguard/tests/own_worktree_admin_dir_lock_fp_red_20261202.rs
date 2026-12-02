#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02 (false positive): from a linked worktree, removing a stale
//! lock in that worktree's OWN admin dir (`<main>/.git/worktrees/<own>/index.lock`)
//! is Deny with no approval prompt, so only a human can clear it.
//!
//! Observed 2026-12-02 on the live hook 0.2.1192 (session 7177fd2a): a stalled
//! subagent left `.git/worktrees/fix-887c26fe/index.lock` (0 bytes, no git
//! process); `git commit` failed; `rm` of it was refused verbatim:
//! "… inside the main checkout …; from a linked worktree the main tree is not
//! yours to delete or write (CLAUDE.md §8)". The user chose 「Claude に消させる」,
//! the re-run was Deny again, and the user had to run `! rm …` themselves.
//!
//! `.git/worktrees/<own>/` holds the linked worktree's own index, HEAD and
//! locks: it is git's storage for THIS worktree, not the main checkout's
//! working tree that §8 protects. This test pins only "not Deny" (an Ask the
//! human can approve is acceptable); other worktrees' admin dirs and the rest
//! of `.git/` are out of scope here.
//!
//! Does NOT prove: what the right verdict is for `<main>/.git/index.lock` or for
//! another worktree's admin dir.

#[path = "support/bounded.rs"]
mod bounded;

use std::path::Path;
use std::process::{Command, Stdio};

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .status()
        .unwrap();
    assert!(st.success(), "git {args:?} failed in {}", dir.display());
}

fn decision(cwd: &Path, home: &Path, command: &str) -> String {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "cwd": cwd.to_str().unwrap(),
        "tool_input": { "command": command },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    hook.env("HOME", home)
        .env(
            "CLAUDE_CODE_SESSION_ID",
            format!("wtlock-{}", std::process::id()),
        )
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".to_string();
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"));
    let h = doc.get("hookSpecificOutput");
    let d = h
        .and_then(|h| h.get("permissionDecision"))
        .and_then(|v| v.as_str())
        .unwrap_or("allow");
    let why = h
        .and_then(|h| h.get("permissionDecisionReason"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    format!("{d} | {why}")
}

#[test]
#[ignore = "RED(7141fb2b): rm of the own worktree's admin-dir lock is Deny by the main-tree rule"]
fn removing_own_worktree_admin_lock_is_not_deny() {
    let base = std::env::temp_dir().join(format!("bg-wtlock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let main = base.join("main");
    let wt = base.join("wt");
    let home = base.join("home");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    std::fs::write(main.join("a.txt"), "a\n").unwrap();
    git(&main, &["add", "a.txt"]);
    git(&main, &["commit", "-q", "-m", "init"]);
    git(
        &main,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "wt"],
    );
    let main = main.canonicalize().unwrap();
    let wt = wt.canonicalize().unwrap();
    let lock = main.join(".git/worktrees/wt/index.lock");
    std::fs::write(&lock, "").unwrap();

    // Precondition: the lock really is this worktree's index lock.
    let gitdir = std::fs::read_to_string(wt.join(".git")).unwrap();
    assert!(
        gitdir.trim().ends_with(".git/worktrees/wt"),
        "precondition: {gitdir:?}"
    );

    let got = decision(&wt, &home, &format!("rm {}", lock.display()));
    let _ = std::fs::remove_dir_all(&base);
    assert!(!got.starts_with("deny"), "{got}");
}
