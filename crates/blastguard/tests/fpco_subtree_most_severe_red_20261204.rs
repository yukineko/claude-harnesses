#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED probe (2026-12-04): inside ONE named directory, a file judged Ask (a
//! GitHub Actions workflow file, `protected-workflow-file`) sorts before a
//! Q3/Q4 deny-target file (`crates/<p>/hooks/hooks.json`). Most-severe rule
//! (Deny > Ask): `git checkout <rev> -- <dir>` must be Deny. The
//! `Kind::Subtree` arm of `git_write_target_verdict_one` uses `find_map`
//! (write_targets.rs), which stops at the first finding (the Ask).
//!
//! Controls: the deny-target file named alone, and a sibling dir holding only
//! the deny-target file, must also be Deny; otherwise the cause is not the
//! subtree ordering.
//!
//! Suspect 2 (one file both protected-Ask and deny-target) is not probed:
//! see report (no known path that is both).
//!
//! DOES NOT PROVE: the real `$HOME`, other git versions.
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

fn put(p: PathBuf, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all(scratch::scratch_path("claude-askrules")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("fpco-subtree-severe-")
            .tempdir_in(scratch::scratch_path("claude-askrules"))
            .unwrap();
        let base = dir.path().to_path_buf();
        put(base.join("home/.claude/settings.json"), "{}");
        let main = base.join("main");
        // `.github/...` sorts before `hooks/`: Ask file first, deny file second.
        put(
            main.join("crates/foo/.github/workflows/ci.yml"),
            "on: push\n",
        );
        put(main.join("crates/foo/hooks/hooks.json"), "{}\n");
        put(main.join("crates/bar/hooks/hooks.json"), "{}\n");
        put(main.join("src/lib.rs"), "l\n");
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
        git(&main, &["branch", "old"]);
        // Fixture self-check: listing order (run from the repo root, since
        // pinned() sets GIT_CEILING_DIRECTORIES to the dir's parent).
        let ls = git_env::pinned(&main)
            .args(["ls-files", "--", "crates/foo"])
            .output()
            .unwrap();
        let listed = String::from_utf8_lossy(&ls.stdout).into_owned();
        assert_eq!(
            listed.lines().collect::<Vec<_>>(),
            vec![
                "crates/foo/.github/workflows/ci.yml",
                "crates/foo/hooks/hooks.json"
            ],
            "fixture: Ask file must sort before deny file"
        );
        let wt = base.join("wt");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "side", wt.to_str().unwrap()],
        );
        assert!(
            wt.join("crates/foo/hooks/hooks.json").is_file(),
            "fixture: linked worktree"
        );
        Fx {
            _dir: dir,
            base,
            cwd: wt,
        }
    }
}

/// (decision, reason) — decision is "allow" when the hook prints nothing.
fn verdict(fx: &Fx, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "fpco-subtree-severe",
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

const CONTROLS: &[&str] = &[
    "git checkout old -- crates/foo/hooks/hooks.json",
    "git checkout old -- crates/bar",
];
const SUBJECTS: &[&str] = &[
    "git checkout old -- crates/foo",
    "git restore --source old -- crates/foo",
    "git checkout -- crates/foo",
];

#[test]
fn subtree_later_deny_not_hidden_by_earlier_ask() {
    let fx = Fx::new();
    let mut bad = Vec::new();
    for c in CONTROLS {
        let (d, r) = verdict(&fx, c);
        eprintln!("CONTROL {c:?} -> {d}: {r}");
        if d != "deny" {
            bad.push(format!("CONTROL {c:?} -> {d} (want deny): {r}"));
        }
    }
    for c in SUBJECTS {
        let (d, r) = verdict(&fx, c);
        eprintln!("SUBJECT {c:?} -> {d}: {r}");
        if d != "deny" {
            bad.push(format!("SUBJECT {c:?} -> {d} (want deny): {r}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
