// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 611a3885 (decision fde-decide-58eac4aefe25): P-wants keeps blocking
//! while background tasks run (spec R5), and its reason must tell the model to
//! wait with `sleep` inside the same turn.
//!
//! Does not prove: that the hint actually saves turns in a real session.

mod stage3_p4_support;

use serde_json::json;
use stage3_p4_support::*;
use std::fs;
use std::process::{Command, Stdio};

fn git(f: &Fixture, args: &[&str]) {
    let st = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(&f.project)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn git");
    assert!(st.success(), "git {args:?} failed");
}

#[test]
#[ignore = "backlog RED: the P-wants block with background tasks gives no sleep-in-turn hint"]
fn block_with_background_tasks_hints_to_sleep_in_the_same_turn() {
    let f = Fixture::new();
    git(&f, &["init"]);
    git(&f, &["commit", "--allow-empty", "-m", "init"]);
    f.set("circuit", "{\"verdict\":\"continue\"}\n", 0);
    let dir = f.project.join(".backlog");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("wants.toml"),
        "[[want]]\nid = \"c0ffee01\"\ntitle = \"teach the widget to sing\"\nnotes = \"\"\n\
         priority = \"p1\"\nproject = \"\"\nstatus = \"captured\"\ncaptured_at = 1797992672\n",
    )
    .unwrap();

    let mut p = f.payload(false);
    p["background_tasks"] = json!([{"id": "bg1"}]);
    let o = f.run_with_payload(&p);
    o.assert_block();
    let reason = o.reason();
    assert!(reason.contains("c0ffee01"), "P-wants block: {reason}");
    assert!(
        reason.contains("sleep"),
        "reason must hint at waiting with sleep in the same turn: {reason}"
    );
}
