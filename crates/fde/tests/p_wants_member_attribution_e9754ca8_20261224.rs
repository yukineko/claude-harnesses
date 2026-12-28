// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want e9754ca8 (user ruling 2026-12-24, attribution bug): the P-wants
//! predicate of `fde stop-gate` blocked MEMBER sessions (distill-only sessions
//! that are neither the backlog driver nor the session-master) with the
//! master's wants, so they could never stop.
//!
//! Pinned behaviour:
//! - a session that is neither the registered backlog driver for the project
//!   (`<HOME>/.backlog/drivers/<bucket>/<fnv(session)>.driver`) nor the
//!   session-master of the repo group
//!   (`<SESSION_MASTER_HOME or HOME/.session-master>/groups/<sha256(git common
//!   dir)[..16]>/state.json`, field `master`) must NOT be blocked by wants;
//! - the driver and the master are still blocked;
//! - cannot determine (driver registry unreadable, master unreadable) keeps
//!   the block (CLAUDE.md section 3).
//!
//! Run: `cargo test -p fde --test p_wants_member_attribution_e9754ca8_20261224`.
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

/// `<HOME>/.session-master/groups/<sha256(common dir)[..16]>/state.json`
/// naming `master` (HOME is the fixture's temp home; the real one is never read).
fn set_master(f: &Fixture, master: &str) {
    let common = f.project.join(".git");
    let digest = Sha256::digest(common.to_string_lossy().as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    let dir = f
        .home
        .join(".session-master")
        .join("groups")
        .join(&hex[..16]);
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("state.json"),
        format!("{{\"master\":\"{master}\",\"sessions\":{{}},\"queue\":[]}}"),
    )
    .unwrap();
}

fn register_driver(f: &Fixture, session: &str) {
    f.register_record(
        &Fixture::bucket_of(&f.project_str()),
        &f.project_str(),
        session,
    );
}

#[track_caller]
fn assert_wants_block(o: &Outcome) {
    o.assert_block();
    let r = o.reason();
    assert!(r.contains(ID), "reason names the want id\n{}", o.dbg());
}

// ---- the bug: a member (neither driver nor master) must not be blocked

#[test]
fn member_session_is_not_blocked_by_the_masters_wants() {
    let f = repo(MEMBER);
    set_master(&f, MASTER);
    register_driver(&f, MASTER);
    for active in [false, true] {
        f.run(active).assert_allow();
    }
}

#[test]
fn member_session_is_not_blocked_when_master_is_named_but_no_driver_is_registered() {
    let f = repo(MEMBER);
    set_master(&f, MASTER);
    f.run(false).assert_allow();
}

#[test]
fn member_session_with_background_tasks_is_not_blocked() {
    let f = repo(MEMBER);
    set_master(&f, MASTER);
    register_driver(&f, MASTER);
    let mut p = f.payload(false);
    p["background_tasks"] = serde_json::json!([{"id": "bg1"}]);
    f.run_with_payload(&p).assert_allow();
}

// ---- the driver / the master keep the block (controls)

#[test]
fn registered_driver_is_still_blocked() {
    let f = repo(MASTER);
    register_driver(&f, MASTER);
    assert_wants_block(&f.run(false));
    assert_wants_block(&f.run(true));
}

#[test]
fn driver_that_is_not_the_master_is_still_blocked() {
    let f = repo(MEMBER);
    set_master(&f, MASTER);
    register_driver(&f, MEMBER);
    assert_wants_block(&f.run(false));
}

#[test]
fn session_master_without_driver_registration_is_still_blocked() {
    let f = repo(MASTER);
    set_master(&f, MASTER);
    assert_wants_block(&f.run(false));
    assert_wants_block(&f.run(true));
}

// ---- cannot determine -> keep today's behaviour (block)

#[test]
fn no_master_record_and_no_driver_registration_stays_blocked() {
    let f = repo(MEMBER);
    assert_wants_block(&f.run(false));
}

#[test]
fn unparsable_master_state_keeps_the_block() {
    let f = repo(MEMBER);
    set_master(&f, MASTER);
    let groups = f.home.join(".session-master").join("groups");
    for e in fs::read_dir(&groups).unwrap() {
        fs::write(e.unwrap().path().join("state.json"), "{not json").unwrap();
    }
    register_driver(&f, MASTER);
    assert_wants_block(&f.run(false));
}

#[test]
fn unreadable_driver_registry_keeps_the_block() {
    let f = repo(MEMBER);
    set_master(&f, MASTER);
    // This session's own record is not a JSON object with a project: the
    // registry scan cannot tell whether this session is a driver.
    let dir = f.drivers_bucket();
    fs::create_dir_all(&dir).unwrap();
    fs::write(f.driver_path(MEMBER), "{").unwrap();
    assert_wants_block(&f.run(false));
}
