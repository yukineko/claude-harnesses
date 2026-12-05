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
    decision_tool(cwd, home, "Bash", serde_json::json!({ "command": command }))
}

fn decision_tool(cwd: &Path, home: &Path, tool: &str, input: serde_json::Value) -> String {
    let payload = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": tool,
        "cwd": cwd.to_str().unwrap(),
        "tool_input": input,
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

/// Repo with main + linked worktrees `wt` (own) and `other`.
fn fixture(
    tag: &str,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let base = std::env::temp_dir().join(format!("bg-wtlock-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let main = base.join("main");
    let home = base.join("home");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    git(&main, &["init", "-q", "-b", "main"]);
    std::fs::write(main.join("a.txt"), "a\n").unwrap();
    git(&main, &["add", "a.txt"]);
    git(&main, &["commit", "-q", "-m", "init"]);
    for (n, b) in [("wt", "wt"), ("other", "other")] {
        let p = base.join(n);
        git(
            &main,
            &["worktree", "add", "-q", p.to_str().unwrap(), "-b", b],
        );
    }
    let main = main.canonicalize().unwrap();
    let wt = base.join("wt").canonicalize().unwrap();
    (base, main, wt, home)
}

/// Only `rm` is exempted: an Edit of the own admin lock stays Deny.
#[test]
fn edit_of_own_admin_lock_stays_deny() {
    let (base, main, wt, home) = fixture("edit");
    let head_lock = main.join(".git/worktrees/wt/HEAD.lock");
    std::fs::write(&head_lock, "ref: refs/heads/wt\n").unwrap();
    let got = decision_tool(
        &wt,
        &home,
        "Edit",
        serde_json::json!({
            "file_path": head_lock.to_str().unwrap(),
            "old_string": "refs/heads/wt",
            "new_string": "refs/heads/main",
        }),
    );
    let _ = std::fs::remove_dir_all(&base);
    assert!(got.starts_with("deny"), "{got}");
}

/// Only `rm` is exempted: a Write through a symlink to the own admin dir
/// stays Deny.
#[test]
fn write_via_symlink_to_own_admin_lock_stays_deny() {
    let (base, main, wt, home) = fixture("symw");
    let adm = base.join("adm");
    std::os::unix::fs::symlink(main.join(".git/worktrees/wt"), &adm).unwrap();
    let got = decision_tool(
        &wt,
        &home,
        "Write",
        serde_json::json!({
            "file_path": adm.join("index.lock").to_str().unwrap(),
            "content": "x",
        }),
    );
    let _ = std::fs::remove_dir_all(&base);
    assert!(got.starts_with("deny"), "{got}");
}

/// Control: the exemption is exactly index.lock / HEAD.lock of the own admin
/// dir. Removing the admin dir itself, the main tree's own index.lock, and
/// another worktree's index.lock all keep the Deny.
#[test]
fn admin_lock_exemption_is_exact() {
    let (base, main, wt, home) = fixture("ctl");
    let own = main.join(".git/worktrees/wt");
    let head_lock = own.join("HEAD.lock");
    std::fs::write(&head_lock, "").unwrap();
    let other_lock = main.join(".git/worktrees/other/index.lock");
    std::fs::write(&other_lock, "").unwrap();
    let main_lock = main.join(".git/index.lock");
    std::fs::write(&main_lock, "").unwrap();

    let head = decision(&wt, &home, &format!("rm {}", head_lock.display()));
    let dir = decision(&wt, &home, &format!("rm -r {}", own.display()));
    let other = decision(&wt, &home, &format!("rm {}", other_lock.display()));
    let main_idx = decision(&wt, &home, &format!("rm {}", main_lock.display()));
    let other_cfg = decision(
        &wt,
        &home,
        &format!("rm {}", own.join("config.lock").display()),
    );
    let _ = std::fs::remove_dir_all(&base);
    assert!(!head.starts_with("deny"), "own HEAD.lock: {head}");
    assert!(dir.starts_with("deny"), "own admin dir rm -r: {dir}");
    assert!(other.starts_with("deny"), "other worktree lock: {other}");
    assert!(
        main_idx.starts_with("deny"),
        "main .git/index.lock: {main_idx}"
    );
    assert!(
        other_cfg.starts_with("deny"),
        "own admin other file: {other_cfg}"
    );
}
