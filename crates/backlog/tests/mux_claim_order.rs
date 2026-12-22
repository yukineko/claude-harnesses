#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/fde-multiplex.md T1 (§4.1, §4.3, §4.4): `next --claim` and asks.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first.
//!
//! Answering: spec §4.3 forbids a model-writable `ask answer` CLI; only the
//! PostToolUse hook writes `answered`. So the test plays the hook: it rewrites
//! the ask record's `status` to "answered" and sets `answer` directly in the
//! ask store (test author's choice). The ask is created through the real
//! `ask park` CLI so the record schema is the implementation's own.
//!
//! Isolated HOME (the Fixture's): real asks / claims are never touched.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;

const S1: &str = "sess-parker-1111";
const S2: &str = "sess-next-2222";
const S3: &str = "sess-resume-3333";

fn run_as(f: &Fixture, s: &str, args: &[&str]) -> common::Out {
    f.run_env(args, &[("CLAUDE_CODE_SESSION_ID", s)])
}

fn json_files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            json_files_under(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

fn claim_id(f: &Fixture, s: &str) -> String {
    let o = run_as(f, s, &["next", "--claim"]);
    assert_eq!(o.code, 0, "claim must succeed: {}", o.both());
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be task JSON ({e}): {}", o.stdout));
    v["id"].as_str().unwrap().to_owned()
}

/// Park `id` (claimed by S1) with a question. Setup precondition: must work.
fn park(f: &Fixture, id: &str) {
    let qf = f.home.join("q.txt");
    std::fs::write(&qf, "Which option?").unwrap();
    let o = run_as(
        f,
        S1,
        &[
            "ask",
            "park",
            "--task",
            id,
            "--question-file",
            qf.to_str().unwrap(),
        ],
    );
    assert_eq!(o.code, 0, "setup: park must succeed: {}", o.both());
}

/// Play the PostToolUse hook: mark every ask record answered.
fn answer_all_asks(f: &Fixture) {
    let mut files = Vec::new();
    json_files_under(&f.home.join(".backlog").join("asks"), &mut files);
    assert!(!files.is_empty(), "setup: an ask record must exist");
    for p in files {
        let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        v["status"] = "answered".into();
        v["answer"] = "Option A".into();
        std::fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    }
}

#[test]
fn positive_control_without_asks_oldest_pending_is_claimed_first() {
    // Guards the ordering premise: absent an ask, A (older) precedes B.
    let f = Fixture::new("mux-order-control");
    let a = f.add("older task A");
    let _b = f.add("newer task B");
    assert_eq!(claim_id(&f, S2), a, "baseline order is oldest first");
}

#[test]
fn open_ask_task_is_not_returned_by_next_claim() {
    let f = Fixture::new("mux-order-open");
    let a = f.add("older task A");
    let b = f.add("newer task B");
    assert_eq!(claim_id(&f, S1), a);
    park(&f, &a);

    let got = claim_id(&f, S2);
    assert_eq!(
        got, b,
        "A has an open ask; next --claim must skip it and return B (not A)"
    );
}

#[test]
fn open_ask_is_not_claimable_even_by_id() {
    let f = Fixture::new("mux-order-open-by-id");
    let a = f.add("task A");
    assert_eq!(claim_id(&f, S1), a);
    park(&f, &a);

    let o = run_as(&f, S2, &["next", "--claim", "--id", &a]);
    assert_ne!(
        o.code,
        0,
        "an awaiting-human task must not be claimed by id: {}",
        o.both()
    );
}

#[test]
fn answered_ask_task_is_returned_before_other_pending_tasks() {
    let f = Fixture::new("mux-order-answered");
    // X is the OLDER pending task; A is newer but is the one that parked.
    // Without resume priority the queue order would hand out X first.
    let x = f.add("older pending task X");
    let a = f.add("task A that will park");
    let o = run_as(&f, S1, &["next", "--claim", "--id", &a]);
    assert_eq!(o.code, 0, "setup: claim A by id: {}", o.both());
    park(&f, &a);
    let c = f.add("newest pending task C");
    assert_ne!(c, a);

    answer_all_asks(&f);

    let got = claim_id(&f, S3);
    assert_eq!(
        got, a,
        "answered A must be resumed before pending X and C (spec §4.1 resume priority); X={x}"
    );
}
