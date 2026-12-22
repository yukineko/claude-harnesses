#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/fde-multiplex.md T2 (§4.1, §4.2, §7 point 3): `backlog ask park`.
//!
//! Written by an independent test author (CLAUDE.md 2(a)), RED first.
//!
//! CLI under test (spec §4.2 names it): `backlog ask park --task <ID>
//! --question-file <F>`. Spec gaps filled by the test author (see the commit
//! body): the claimant is the session in CLAUDE_CODE_SESSION_ID; the ask store
//! is found by walking `$HOME/.backlog/asks` (the project-slug directory name
//! is not fixed by the spec); a record is a `*.json` file carrying `task_id`,
//! `question` and `status`.
//!
//! Everything runs against an isolated HOME (the Fixture's), so the real
//! `~/.backlog/asks` and the real claim ledger are never touched.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;

const S1: &str = "sess-parker-1111";

fn run_as(f: &Fixture, args: &[&str]) -> common::Out {
    f.run_env(args, &[("CLAUDE_CODE_SESSION_ID", S1)])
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

fn ask_records(f: &Fixture) -> Vec<serde_json::Value> {
    let mut files = Vec::new();
    json_files_under(&f.home.join(".backlog").join("asks"), &mut files);
    files.sort();
    files
        .iter()
        .map(|p| serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap())
        .collect()
}

fn leased_ids(f: &Fixture) -> Vec<String> {
    let mut files = Vec::new();
    json_files_under(&f.home.join(".backlog").join("claims"), &mut files);
    let mut ids = Vec::new();
    for p in files {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        for e in v["entries"].as_array().cloned().unwrap_or_default() {
            ids.push(e["id"].as_str().unwrap().to_owned());
        }
    }
    ids.sort();
    ids
}

fn claim(f: &Fixture) -> String {
    let o = run_as(f, &["next", "--claim"]);
    assert_eq!(o.code, 0, "claim must succeed: {}", o.both());
    let v: serde_json::Value = serde_json::from_str(o.stdout.trim()).unwrap();
    v["id"].as_str().unwrap().to_owned()
}

fn question_file(f: &Fixture, text: &str) -> String {
    let p = f.home.join("question.txt");
    std::fs::write(&p, text).unwrap();
    p.to_str().unwrap().to_owned()
}

const QUESTION: &str = "Delete the production table? (verbatim question text)";

#[test]
fn positive_control_claim_then_lease_visible() {
    // Guards the fixture: the claim exists before park, so "released after
    // park" cannot pass because the claim never existed.
    let f = Fixture::new("mux-park-control");
    let id = f.add("task needing a human");
    assert_eq!(claim(&f), id);
    assert_eq!(leased_ids(&f), vec![id]);
    assert!(ask_records(&f).is_empty(), "no ask before any park");
}

#[test]
fn park_releases_the_claim_and_writes_exactly_one_open_ask() {
    let f = Fixture::new("mux-park-ok");
    let id = f.add("task needing a human");
    assert_eq!(claim(&f), id);
    let qf = question_file(&f, QUESTION);

    let o = run_as(&f, &["ask", "park", "--task", &id, "--question-file", &qf]);
    assert_eq!(o.code, 0, "park must succeed: {}", o.both());
    assert!(
        !o.stderr.contains("unrecognized subcommand") && !o.stderr.contains("unexpected argument"),
        "park must be a real subcommand: {}",
        o.stderr
    );

    assert!(
        leased_ids(&f).is_empty(),
        "park must release the claim (slot frees up): {:?}",
        leased_ids(&f)
    );
    let recs = ask_records(&f);
    assert_eq!(recs.len(), 1, "exactly one ask record: {recs:?}");
    assert_eq!(recs[0]["task_id"], id.as_str());
    assert_eq!(recs[0]["status"], "open");
    assert_eq!(
        recs[0]["question"], QUESTION,
        "the question is recorded verbatim"
    );
}

#[test]
fn park_with_unwritable_ask_dir_fails_nonzero_and_keeps_the_claim() {
    let f = Fixture::new("mux-park-unwritable");
    let id = f.add("task needing a human");
    assert_eq!(claim(&f), id);
    let qf = question_file(&f, QUESTION);

    // `asks` is a regular file, so no ask directory can be created under it.
    // (Portable; does not depend on chmod being honoured.)
    std::fs::create_dir_all(f.home.join(".backlog")).unwrap();
    std::fs::write(f.home.join(".backlog").join("asks"), b"not a directory").unwrap();

    let o = run_as(&f, &["ask", "park", "--task", &id, "--question-file", &qf]);
    assert_ne!(
        o.code,
        0,
        "an unwritable ask store must fail park: {}",
        o.both()
    );
    assert!(
        !o.stderr.contains("unrecognized subcommand") && !o.stderr.contains("unexpected argument"),
        "the refusal must be about the ask store, not a missing subcommand: {}",
        o.stderr
    );
    assert_eq!(
        leased_ids(&f),
        vec![id.clone()],
        "claim must be KEPT when the ask could not be recorded (spec §7 point 3)"
    );
    // Neither failed nor done: the task is still an ordinary open task.
    let l = f.run(&["list"]);
    assert!(l.stdout.contains(&id), "task still listed: {}", l.both());
}
