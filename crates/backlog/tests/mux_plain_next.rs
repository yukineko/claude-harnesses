#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/fde-multiplex.md §4.1 / §6 (review b676 F3): plain `next` and asks.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first.
//!
//! A task parked on an open ask is awaiting the human, so it must not count as
//! pending work for the pure-read `backlog next --project P` (the fde stop-gate
//! pending probe). Only `next --claim` skipped such tasks before.
//!
//! Answering is simulated as in mux_claim_order.rs: the test rewrites the ask
//! record (the PostToolUse hook is the only real writer, spec §4.3).
//! Isolated HOME (the Fixture's): real asks / claims are never touched.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;

const S1: &str = "sess-parker-1111";
const EMPTY: &str = "no pending tasks";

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

/// Claim `id` as S1 and park it with a question. Setup: must work.
fn claim_and_park(f: &Fixture, id: &str) {
    let o = run_as(f, S1, &["next", "--claim", "--id", id]);
    assert_eq!(o.code, 0, "setup: claim {id}: {}", o.both());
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
    assert_eq!(o.code, 0, "setup: ask park must succeed: {}", o.both());
}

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

fn plain_next(f: &Fixture) -> common::Out {
    let p = f.project();
    f.run(&["next", "--project", &p])
}

fn id_of(o: &common::Out) -> String {
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be task JSON ({e}): {}", o.both()));
    v["id"].as_str().expect("task id").to_string()
}

#[test]
fn parked_only_task_is_not_returned_by_plain_next() {
    let f = Fixture::new("mux-plain-only");
    let t = f.add("task T that will park");
    claim_and_park(&f, &t);
    let o = plain_next(&f);
    assert_eq!(o.code, 0, "empty queue is exit 0: {}", o.both());
    assert!(
        o.stdout.trim() == EMPTY,
        "T awaits the human; plain next must print the empty form, got: {}",
        o.both()
    );
}

#[test]
fn parked_task_is_skipped_in_favour_of_other_pending() {
    let f = Fixture::new("mux-plain-other");
    let t = f.add("task T that will park");
    claim_and_park(&f, &t);
    let u = f.add("task U pending");
    let o = plain_next(&f);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(id_of(&o), u, "plain next must skip parked T: {}", o.both());
}

#[test]
fn answered_ask_task_returns_again_before_other_pending() {
    let f = Fixture::new("mux-plain-answered");
    let t = f.add("task T that will park");
    claim_and_park(&f, &t);
    let _u = f.add("task U pending");
    answer_all_asks(&f);
    let o = plain_next(&f);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(
        id_of(&o),
        t,
        "answered T resumes first, as in next --claim (spec §4.1): {}",
        o.both()
    );
}

#[test]
fn unreadable_ask_store_makes_plain_next_fail_closed() {
    let f = Fixture::new("mux-plain-unreadable");
    let t = f.add("task T");
    let _u = f.add("task U");
    let _ = &t;
    std::fs::create_dir_all(f.home.join(".backlog")).unwrap();
    std::fs::write(f.home.join(".backlog").join("asks"), "not a dir").unwrap();
    let o = plain_next(&f);
    assert_ne!(
        o.code,
        0,
        "undeterminable ask state must not read as a clean queue: {}",
        o.both()
    );
    assert!(
        o.stdout.trim() != EMPTY && !o.stdout.contains("\"id\""),
        "must print neither a task nor the empty form: {}",
        o.both()
    );
}

#[test]
fn control_without_asks_dir_plain_next_returns_oldest_pending() {
    let f = Fixture::new("mux-plain-control");
    let a = f.add("older task A");
    let _b = f.add("newer task B");
    assert!(!f.home.join(".backlog").join("asks").exists());
    let o = plain_next(&f);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(id_of(&o), a, "baseline: oldest pending: {}", o.both());
}
