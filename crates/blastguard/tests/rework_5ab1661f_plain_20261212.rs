#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Backlog 5ab1661f rework (2026-11-30): verdict tests through the real
//! `blastguard` hook binary, fake `$HOME`. Nothing is ever run against a
//! system directory; every command is only judged.
//!
//! 1. every `--work-tree` value is judged (an earlier real `--work-tree=/etc`
//!    is not dropped by a later one) — fail-open, must be `deny`;
//! 2. `git config core.worktree` (a read, no value) before a git command is
//!    `allow` — false positive;
//! 3. `echo "GIT_DIR=$x"` is an argument, not an assignment — `allow`;
//! 4. the git-environment table covers GIT_INDEX_FILE / GIT_COMMON_DIR /
//!    GIT_CONFIG_* — fail-open, must be `deny`.
//!
//! DOES NOT PROVE: real `$HOME`; any other git behaviour; that an Ask reaches
//! a human.
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/scratch.rs"]
mod scratch;

use std::process::Command;

fn verdict(cmd: &str) -> String {
    let root = scratch::scratch_path("claude-wt-verify");
    std::fs::create_dir_all(&root).unwrap();
    let dir = tempfile::Builder::new()
        .prefix("rw5ab-")
        .tempdir_in(&root)
        .unwrap();
    let base = dir.path().canonicalize().unwrap();
    let home = base.join("home");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    // A real repository as cwd: a `git rm` there is judged on its work tree.
    let repo = home.join("src/repo");
    std::fs::create_dir_all(&repo).unwrap();
    std::fs::write(repo.join("settings.json"), "{}\n").unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "."][..],
        &["commit", "-q", "-m", "init"][..],
    ] {
        let st = git_env::pinned(&repo)
            .args(args)
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@t")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@t")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(st.success(), "fixture git {args:?}");
    }
    let payload = serde_json::json!({
        "session_id": "rework-5ab1661f",
        "hook_event_name": "PreToolUse",
        "cwd": repo,
        "tool_name": "Bash",
        "tool_input": { "command": cmd }
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .env("HOME", &home)
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store-approvals"))
        .env("BLASTGUARD_BLOCK_LOG_DIR", base.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", base.join("relay"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("BLASTGUARD_ASK_RULES")
        .env_remove("TMPDIR")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&repo);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must always exit 0");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        eprintln!("RW5AB [{cmd}] allow");
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
        .to_string();
    eprintln!(
        "RW5AB [{cmd}] {d}: {}",
        v["hookSpecificOutput"]["permissionDecisionReason"]
    );
    d
}

fn deny_case(cmd: &str) {
    assert_eq!(verdict(cmd), "deny", "{}", cmd);
}

fn allow_case(cmd: &str) {
    assert_eq!(verdict(cmd), "allow", "{}", cmd);
}

// 1. duplicate --work-tree: the earlier real value is judged too.
#[test]
fn single_wt_etc_control() {
    deny_case("git --work-tree=/etc rm -q -f settings.json");
}

#[test]
fn dup_wt_etc_then_other() {
    deny_case("git --work-tree=/etc --work-tree=/tmp/rw5ab-x rm -q -f settings.json");
}

#[test]
fn dup_wt_etc_then_separate() {
    deny_case("git --work-tree=/etc --work-tree /tmp/rw5ab-x rm -q -f settings.json");
}

#[test]
fn dup_wt_separate_etc_then_eq() {
    deny_case("git --work-tree /etc --work-tree=/tmp/rw5ab-x rm -q -f settings.json");
}

#[test]
fn dup_wt_etc_then_brace() {
    deny_case(
        "git --work-tree=/etc --work-tree={/tmp/rw5ab-x,/tmp/rw5ab-y} rm -q -f settings.json",
    );
}

// 2. a config READ is not a write.
// re-anchored at integration with FGH (a80a1fea/5bef2229/9c16942b): bare
// `git config core.worktree` is range-Deny as a whole (ruling: range-Deny
// areas that keep yielding holes); the read stays available as `--get` below.
#[test]
fn config_read_core_worktree_then_git() {
    deny_case("git config core.worktree && git status");
}

#[test]
fn config_get_core_worktree_then_git() {
    allow_case("git config --get core.worktree && git status");
}

// 3. quotes: an argument is not an assignment.
#[test]
fn echo_quoted_git_dir_expansion() {
    allow_case("echo \"GIT_DIR=$x\"");
}

#[test]
fn echo_quoted_git_dir_then_git() {
    allow_case("echo \"GIT_DIR=$x\"; git status");
}

#[test]
fn echo_quoted_git_dir_literal() {
    allow_case("echo \"GIT_DIR=x\"");
}

#[test]
fn echo_single_quoted_work_tree_then_git() {
    allow_case("echo 'GIT_WORK_TREE=$x'; git status");
}

// 4. the environment table: INDEX_FILE / COMMON_DIR / CONFIG_*.
#[test]
fn env_index_file_nonstatic() {
    deny_case("GIT_INDEX_FILE=$x git status");
}

#[test]
fn env_common_dir_nonstatic() {
    deny_case("GIT_COMMON_DIR=$x git status");
}

#[test]
fn env_config_global_file() {
    deny_case("GIT_CONFIG_GLOBAL=/tmp/rw5ab-cfg git status");
}

#[test]
fn env_config_system_nonstatic() {
    deny_case("GIT_CONFIG_SYSTEM=$x git status");
}

#[test]
fn env_config_count_triple() {
    deny_case(
        "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.worktree GIT_CONFIG_VALUE_0=/etc git status",
    );
}

#[test]
fn env_config_value_export() {
    deny_case("export GIT_CONFIG_VALUE_0=/etc; git status");
}

#[test]
fn env_config_key_printf_v() {
    deny_case("printf -v GIT_CONFIG_KEY_0 %s core.worktree; git status");
}
