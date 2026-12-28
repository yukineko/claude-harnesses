// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog ca370e24: `backlog next --claim --id <ID>` must be idempotent for
//! the SAME claiming session, and fail closed for everyone else.
//!
//! Why: `/fde:loop` claims with `next --claim` and then `fde intake` runs
//! `next --claim --id <ID>` itself, which exits 1 today because the task is
//! already claimed (by the same session).
//!
//! DOES NOT PROVE: that `fde intake` / the /fde:loop SKILL work end to end
//! (only the backlog CLI contract is exercised); that heartbeat/lease aging is
//! unaffected by a re-claim; that concurrent re-claims from the same session
//! are race-free; behaviour for a stale (aged-out) lease; nor the `--out-of-order`
//! interaction. The session identity is `CLAUDE_CODE_SESSION_ID` recorded on
//! the ledger entry (`session_id`).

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

/// (id, session_id) of every lease entry.
fn entries(f: &Fixture) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for p in ledger_files(f) {
        let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
        for e in v["entries"].as_array().cloned().unwrap_or_default() {
            out.push((
                e["id"].as_str().unwrap().to_owned(),
                e["session_id"].as_str().map(str::to_owned),
            ));
        }
    }
    out.sort();
    out
}

fn run_as(f: &Fixture, session: &str, args: &[&str]) -> common::Out {
    f.run_env(args, &[("CLAUDE_CODE_SESSION_ID", session)])
}

fn claim_json(out: &common::Out) -> serde_json::Value {
    serde_json::from_str(out.stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be the task JSON ({e}): {}", out.both()))
}

fn keys(v: &serde_json::Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
    k.sort();
    k
}

#[test]
fn control_fresh_claim_by_id_works() {
    let f = Fixture::new("ca37-fresh");
    let id = f.add("only task");
    let out = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(out.code, 0, "fresh claim by id: {}", out.both());
    assert_eq!(claim_json(&out)["id"], id.as_str());
    assert_eq!(entries(&f), vec![(id, Some(S1.to_owned()))]);
}

#[test]
fn same_session_reclaim_by_id_succeeds_without_duplicate_record() {
    let f = Fixture::new("ca37-same");
    let id = f.add("claimed then registered");
    let first = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(first.code, 0, "first claim: {}", first.both());

    let second = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(
        second.code,
        0,
        "re-claim by the SAME session must succeed: {}",
        second.both()
    );
    let (a, b) = (claim_json(&first), claim_json(&second));
    assert_eq!(b["id"], id.as_str());
    assert_eq!(keys(&a), keys(&b), "same output shape as a fresh claim");
    assert_eq!(
        entries(&f),
        vec![(id, Some(S1.to_owned()))],
        "still exactly one claim record, still owned by S1"
    );
}

#[test]
fn different_session_reclaim_by_id_still_refused_owner_unchanged() {
    let f = Fixture::new("ca37-other");
    let id = f.add("held by S1");
    let first = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(first.code, 0, "{}", first.both());
    let before = ledger_bytes(&f);

    let out = run_as(&f, S2, &["next", "--claim", "--id", &id]);
    assert_eq!(out.code, 1, "other session must be refused: {}", out.both());
    assert_eq!(ledger_bytes(&f), before, "a refusal changes nothing");
    assert_eq!(entries(&f), vec![(id, Some(S1.to_owned()))]);
}

#[test]
fn no_session_id_reclaim_by_id_refused() {
    let f = Fixture::new("ca37-nosess");
    let id = f.add("held by S1");
    let first = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(first.code, 0, "{}", first.both());
    let before = ledger_bytes(&f);

    // Empty value: the claim path treats unset and empty identically.
    let out = run_as(&f, "", &["next", "--claim", "--id", &id]);
    assert_eq!(out.code, 1, "absent session must be refused: {}", out.both());
    assert_eq!(ledger_bytes(&f), before, "a refusal changes nothing");
}

#[test]
fn corrupt_claim_record_reclaim_by_id_refused() {
    let f = Fixture::new("ca37-corrupt");
    let id = f.add("held by S1, record then corrupted");
    let first = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(first.code, 0, "{}", first.both());
    let files = ledger_files(&f);
    assert_eq!(files.len(), 1, "one ledger file expected");
    std::fs::write(&files[0], b"{ this is not json").unwrap();
    let before = ledger_bytes(&f);

    let out = run_as(&f, S1, &["next", "--claim", "--id", &id]);
    assert_eq!(
        out.code,
        1,
        "unreadable claim record must refuse, not guess ownership: {}",
        out.both()
    );
    assert_eq!(ledger_bytes(&f), before, "a refusal changes nothing");
}
