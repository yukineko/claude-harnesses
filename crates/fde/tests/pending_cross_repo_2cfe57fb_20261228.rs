#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 2cfe57fb (DoD-C6, 2026-12-28): `<state>/pending.json`
//! is shared by every session and repo, so a `fde pending add` made in repo A
//! shows up in (and blocks) the stop-gate of an unrelated session in repo B.
//! Desired (row text): pending carries its project (repo root); a stop-gate
//! only surfaces the pendings of its own repo.
//! Written by a test author who did not write the implementation.
//! Proves: the stop-gate of a session in another project is not blocked by a
//! pending filed in project A, while A's own session is. Does not prove: the
//! on-disk shape of the project field or `pending list` filtering.

mod common;
mod stage3_p4_support;

use std::process::Command;

use common::code;
use stage3_p4_support::Fixture;

fn add_in(f: &Fixture, q: &str, need: &str) {
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["pending", "add", "--question", q, "--need", need])
        .current_dir(&f.project)
        .env("HOME", &f.home)
        .env("HARNESS_SANDBOX_HOME", &f.home)
        .env("CLAUDE_CODE_SESSION_ID", &f.session)
        .env("FDE_STATE_DIR", &f.state)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .output()
        .unwrap();
    assert_eq!(code(&o), Some(0), "pending add must succeed: {o:?}");
}

#[test]
#[ignore = "RED(2cfe57fb): a pending from repo A blocks repo B stop-gate"]
fn a_pending_filed_in_repo_a_does_not_block_the_stop_gate_of_repo_b() {
    let a = Fixture::for_session("session-in-repo-a");
    let mut b = Fixture::for_session("session-in-repo-b");
    b.state = a.state.clone(); // one account-wide state dir, two different repos
    assert_ne!(a.project, b.project, "fixture: two distinct projects");

    add_in(&a, "q-from-repo-a-judgement", "need-from-repo-a-answer");

    // control: the repo that filed it is blocked on it
    a.run(false).assert_block();
    // desired: an unrelated repo's session is not
    b.run(false).assert_allow();
}
