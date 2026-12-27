// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 83bc6c92 (review R65-5/6 on fix 4766d00b2, `p_wants::attribution`).
//!
//! R65-5: a driver record of THIS session whose project path no longer exists
//! (a removed worktree) was classified "a different repo" by `same_repo`
//! (NotFound -> Ok(false)), so a registered driver could be judged "neither"
//! and stop with wants left. Whether the vanished path was this repo cannot be
//! determined, so it must be Undetermined -> block (CLAUDE.md section 3).
//! Other sessions' records are irrelevant to this session's ownership: the
//! registry scan looks only at this session's own `<fnv(session)>.driver`
//! slug, so a stale record of ANOTHER session must not change a member's
//! allow (pinned below as a control).
//!
//! R65-6: the payload `session_id` vs the session-master stored `master` are
//! compared as strings. Finding (read from crates/session-master/src): the
//! writer stores the session id VERBATIM (`ids()` in hooks.rs: payload
//! `session_id`, else env `CLAUDE_CODE_SESSION_ID`; `session_of` in main.rs:
//! `--session`, else the env var) with no case folding, prefix or trim. The
//! reader (`owner::master_of`) trims the stored value. The only real-world
//! divergence is therefore stored-side surrounding whitespace (an env var with
//! a trailing newline), which the reader already trims; the tests pin that the
//! master stays the Owner (blocked) for both the verbatim pair and that
//! whitespace-padded stored pair. Case/prefix cannot differ: both sides come
//! from the same Claude Code session id string, so no test invents one.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod stage3_p4_support;

use sha2::{Digest, Sha256};
use stage3_p4_support::*;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

const ID: &str = "c0ffee09";
const TITLE: &str = "teach the widget to sing";
const MASTER: &str = "efe84509-master-session";
const MEMBER: &str = "f85b1831-member-session";
const MISSING: &str = "/nonexistent-83bc6c92/removed-worktree";

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn git");
    assert!(st.success(), "git {args:?} failed in {}", dir.display());
}

fn want_body() -> String {
    format!(
        "[[want]]\nid = \"{ID}\"\ntitle = \"{TITLE}\"\nnotes = \"\"\npriority = \"p1\"\n\
         project = \"\"\nstatus = \"captured\"\ncaptured_at = 1797992672\n\n"
    )
}

/// A git repo with one live want; the fixture session is `session`.
fn repo(session: &str) -> Fixture {
    let f = Fixture::for_session(session);
    git(&f.project, &["init"]);
    git(&f.project, &["commit", "--allow-empty", "-m", "init"]);
    f.set("circuit", "{\"verdict\":\"continue\"}\n", 0);
    let d = f.project.join(".backlog");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("wants.toml"), want_body()).unwrap();
    f
}

/// `<HOME>/.session-master/groups/<sha256(common dir)[..16]>/state.json` with
/// `master` stored verbatim as given.
fn set_master_raw(f: &Fixture, stored: &str) {
    let common = f.project.join(".git");
    let digest = Sha256::digest(common.to_string_lossy().as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let dir = f
        .home
        .join(".session-master")
        .join("groups")
        .join(&hex[..16]);
    fs::create_dir_all(&dir).unwrap();
    let state = serde_json::json!({"master": stored});
    fs::write(dir.join("state.json"), state.to_string()).unwrap();
}

/// A driver record of `session` naming `project` (any path, existing or not).
fn register_for(f: &Fixture, project: &str, session: &str) {
    f.register_record(&Fixture::bucket_of(project), project, session);
}

#[track_caller]
fn assert_wants_block(o: &Outcome) {
    o.assert_block();
    let r = o.reason();
    assert!(r.contains(ID), "reason names the want id\n{}", o.dbg());
}

// ---- R65-5

#[test]
fn own_driver_record_with_missing_project_is_undetermined_and_blocks() {
    let f = repo(MEMBER);
    set_master_raw(&f, MASTER);
    register_for(&f, MISSING, MEMBER);
    for active in [false, true] {
        assert_wants_block(&f.run(active));
    }
}

#[test]
fn own_driver_record_with_missing_project_blocks_without_a_master_record() {
    let f = repo(MEMBER);
    register_for(&f, MISSING, MEMBER);
    assert_wants_block(&f.run(false));
}

#[test]
fn own_driver_record_of_a_removed_worktree_blocks() {
    let f = repo(MEMBER);
    set_master_raw(&f, MASTER);
    let wt = f.project.join("wt-removed");
    git(
        &f.project,
        &["worktree", "add", "-b", "gone", wt.to_str().unwrap()],
    );
    let wt_s = wt.to_string_lossy().into_owned();
    register_for(&f, &wt_s, MEMBER);
    git(
        &f.project,
        &["worktree", "remove", "--force", wt.to_str().unwrap()],
    );
    assert!(!wt.exists());
    assert_wants_block(&f.run(false));
}

#[test]
fn another_sessions_stale_record_does_not_affect_a_member() {
    let f = repo(MEMBER);
    set_master_raw(&f, MASTER);
    register_for(&f, MISSING, MASTER);
    f.run(false).assert_allow();
}

// ---- R65-6

#[test]
fn master_stored_verbatim_is_still_the_owner() {
    let f = repo(MASTER);
    set_master_raw(&f, MASTER);
    assert_wants_block(&f.run(false));
    assert_wants_block(&f.run(true));
}

#[test]
fn master_stored_with_trailing_newline_is_still_the_owner() {
    let f = repo(MASTER);
    set_master_raw(&f, &format!("{MASTER}\n"));
    assert_wants_block(&f.run(false));
}

#[test]
fn member_is_still_not_the_owner_when_master_is_whitespace_padded() {
    let f = repo(MEMBER);
    set_master_raw(&f, &format!(" {MASTER}\n"));
    f.run(false).assert_allow();
}
