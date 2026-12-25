// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t17 R3: `backlog next --claim --id <ID>` claims exactly the named task.
//!
//! Written by an independent test author (CLAUDE.md 2(a)). Spec: fde-t17 R3
//! acceptance 1, 2 and 3. Every refusal is checked on three axes: a non-zero
//! exit, a stderr that is a real reason about the task (not clap's
//! "unexpected argument", which is what the flag's absence produces today and
//! must not be accepted as a refusal), and the claim ledger being
//! byte-identical afterwards.

mod common;

use std::path::PathBuf;

use common::Fixture;

const S1: &str = "sess-claimer-1111";
const S2: &str = "sess-other-2222";

fn ledger_files(f: &Fixture) -> Vec<PathBuf> {
    let dir = f.home.join(".backlog").join("claims");
    match std::fs::read_dir(&dir) {
        Ok(rd) => rd
            .map(|e| e.expect("claims entry readable").path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("cannot read {}: {e}", dir.display()),
    }
}

/// Every ledger file's bytes, sorted by path (equality = "no lease changed").
fn ledger_bytes(f: &Fixture) -> Vec<(PathBuf, Vec<u8>)> {
    let mut v: Vec<_> = ledger_files(f)
        .into_iter()
        .map(|p| {
            let b = std::fs::read(&p).expect("read ledger");
            (p, b)
        })
        .collect();
    v.sort();
    v
}

/// Ids of every lease entry across the ledger files.
fn leased_ids(f: &Fixture) -> Vec<String> {
    let mut ids = Vec::new();
    for p in ledger_files(f) {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        for e in v["entries"].as_array().cloned().unwrap_or_default() {
            ids.push(e["id"].as_str().unwrap().to_owned());
        }
    }
    ids.sort();
    ids
}

fn run_as(f: &Fixture, session: &str, args: &[&str]) -> common::Out {
    f.run_env(args, &[("CLAUDE_CODE_SESSION_ID", session)])
}

/// A refusal that is a real reason: non-zero, not an argument-parse error,
/// naming the id, and the ledger untouched.
fn assert_refused(f: &Fixture, out: &common::Out, before: &[(PathBuf, Vec<u8>)], id: &str) {
    assert_ne!(out.code, 0, "must be refused: {}", out.both());
    let both = out.both();
    assert!(
        !both.contains("unexpected argument") && !both.contains("Usage:"),
        "the refusal must be a reason about the task, not a CLI parse error: {both}"
    );
    assert!(
        both.contains(id),
        "the refusal reason must name the requested id {id}: {both}"
    );
    assert_eq!(&ledger_bytes(f), before, "no lease may be added or changed");
}

fn add_p0(f: &Fixture, title: &str) -> String {
    let (o, id) = f.add_extra(
        title,
        &[
            "--repro-test",
            "bash tests/repro_yes.sh",
            "--priority",
            "p0",
        ],
    );
    assert_eq!(o.code, 0, "add {title}: {}", o.both());
    id.expect("added id")
}

/// Proves: naming a task below a claimable p0 is refused without the flag (exit
/// 1, the p0 named, ledger unchanged), and with `--out-of-order` leases only
/// the named task (33a86b1b).
/// Does not prove: other rank pairs, the reason check or the record.
/// Pre-fix: fails at the flagless refusal; the `--out-of-order` half is an
/// unknown argument (exit 2) there and is not observed.
#[test]
fn claim_by_id_takes_only_that_task_even_when_head_is_higher_priority() {
    let f = Fixture::new("t17-claim-id");
    let head = add_p0(&f, "queue head");
    let target = f.add("the one we want");
    assert_ne!(head, target);

    let before = ledger_bytes(&f);
    let out = run_as(&f, S1, &["next", "--claim", "--id", &target]);
    assert_eq!(out.code, 1, "must be refused: {}", out.both());
    assert!(out.stderr.contains(&head), "{}", out.both());
    assert_eq!(ledger_bytes(&f), before, "a refusal leases nothing");

    let out = run_as(
        &f,
        S1,
        &[
            "next",
            "--claim",
            "--id",
            &target,
            "--out-of-order",
            "the user named this task",
        ],
    );
    assert_eq!(out.code, 0, "claim by id must succeed: {}", out.both());
    let v: serde_json::Value = serde_json::from_str(out.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be the task JSON ({e}): {}", out.stdout));
    assert_eq!(
        v["id"],
        target.as_str(),
        "must hand out the named task only"
    );
    assert_eq!(
        leased_ids(&f),
        vec![target.clone()],
        "exactly one lease, on the named task; the higher-priority head must not be leased"
    );
}

#[test]
fn claim_by_id_refuses_failed_task_with_reason_and_no_lease() {
    let f = Fixture::new("t17-failed");
    let id = f.add("will fail");
    let o = f.run(&["fail", &id, "--reason", "t17"]);
    assert_eq!(o.code, 0, "fail: {}", o.both());
    let before = ledger_bytes(&f);
    let out = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_refused(&f, &out, &before, &id);
}

#[test]
fn claim_by_id_refuses_cancelled_task() {
    let f = Fixture::new("t17-cancelled");
    let id = f.add("will be cancelled");
    let o = f.run(&["cancel", &id, "--reason", "t17 test reason"]);
    assert_eq!(o.code, 0, "cancel: {}", o.both());
    let before = ledger_bytes(&f);
    let out = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_refused(&f, &out, &before, &id);
}

#[test]
fn claim_by_id_refuses_unknown_id() {
    let f = Fixture::new("t17-unknown");
    let _real = f.add("exists");
    let before = ledger_bytes(&f);
    let out = run_as(&f, S1, &["next", "--claim", "--id", "no-such-id-0000"]);
    assert_refused(&f, &out, &before, "no-such-id-0000");
    assert!(
        leased_ids(&f).is_empty(),
        "an unknown id must not fall back to claiming the queue head"
    );
}

#[test]
fn claim_by_id_refuses_task_leased_by_another_session() {
    let f = Fixture::new("t17-other-session");
    let id = f.add("held by S1");
    // S1 takes it via plain claim (the only pending task).
    let first = run_as(&f, S1, &["next", "--claim"]);
    assert_eq!(first.code, 0, "setup claim: {}", first.both());
    let before = ledger_bytes(&f);
    let out = run_as(&f, S2, &["next", "--claim", "--id", &id]);
    assert_refused(&f, &out, &before, &id);
}

#[test]
fn claim_by_id_refuses_task_outside_the_tag_scope() {
    let f = Fixture::new("t17-scope");
    let (o, id) = f.add_extra(
        "tagged foo",
        &["--repro-test", "bash tests/repro_yes.sh", "--tag", "foo"],
    );
    assert_eq!(o.code, 0, "add: {}", o.both());
    let id = id.expect("added id");
    let before = ledger_bytes(&f);
    let out = run_as(&f, S1, &["next", "--claim", "--id", &id, "--tag", "bar"]);
    assert_refused(&f, &out, &before, &id);
}

#[test]
fn next_by_id_without_claim_only_reads() {
    let f = Fixture::new("t17-read-only");
    let _head = add_p0(&f, "queue head");
    let target = f.add("read me");
    let store_before = std::fs::read(f.tasks_path()).unwrap();
    let ledger_before = ledger_bytes(&f);

    let out = run_as(&f, S1, &["next", "--id", &target]);
    assert_eq!(out.code, 0, "next --id must read the task: {}", out.both());
    let v: serde_json::Value = serde_json::from_str(out.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be the task JSON ({e}): {}", out.stdout));
    assert_eq!(v["id"], target.as_str());
    assert_eq!(std::fs::read(f.tasks_path()).unwrap(), store_before);
    assert_eq!(ledger_bytes(&f), ledger_before);
}
