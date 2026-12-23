// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-multisession: `fde run claim --req ID [TARGET]` takes a
//! per-requirement lease for the session in CLAUDE_CODE_SESSION_ID.
//! Run: `cargo test -p fde --test multisession_claim`.
//!
//! Every command sets CLAUDE_CODE_SESSION_ID explicitly or removes it
//! explicitly (`Sess::None`), and SESSION_MASTER_HOME is pinned to a temp dir.
//! A refusal assertion is never the only evidence a test has: each one is
//! preceded by a successful claim (premise), because a missing subcommand
//! also exits non-zero.
//! No test runs `fde evidence`; green records are seeded into the ledger
//! directly, as tests/parallel_run_next.rs does.

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{json, Value};

use common::{code, fde_bin, git, parse_resolved, show, stderr, stdout, Engagement, TempPlace};

const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";

#[derive(Clone, Copy)]
enum Sess<'a> {
    Id(&'a str),
    Blank,
    None,
}

struct Fx {
    e: Engagement,
    sm_home: TempPlace,
}

fn fde(fx: &Fx, s: Sess, args: &[&str]) -> Output {
    let mut c = Command::new(fde_bin());
    c.current_dir(&fx.e.repo.root)
        .args(args)
        .env("FDE_STATE_DIR", &fx.e.state.path)
        .env("SESSION_MASTER_HOME", &fx.sm_home.path);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    match s {
        Sess::Id(id) => c.env(SESSION_VAR, id),
        Sess::Blank => c.env(SESSION_VAR, ""),
        Sess::None => c.env_remove(SESSION_VAR),
    };
    c.output().expect("spawn fde")
}

fn must_ok(out: &Output, what: &str) {
    assert_eq!(code(out), Some(0), "{what}: {}", show(out));
}

/// begin + ratify as `sess-a`, then confirm ratified.
fn ratified(reqs: &[(&str, &str)]) -> Fx {
    let fx = Fx {
        e: Engagement::new(reqs),
        sm_home: TempPlace::new("sm-home"),
    };
    let spec = fx.e.spec_str().to_string();
    must_ok(
        &fde(&fx, Sess::Id("sess-a"), &["begin", "--spec", &spec]),
        "begin",
    );
    must_ok(
        &fde(&fx, Sess::Id("sess-a"), &["ratify", "--spec", &spec]),
        "ratify",
    );
    must_ok(&fde(&fx, Sess::Id("sess-a"), &["status"]), "status");
    fx
}

fn target_dir(fx: &Fx) -> PathBuf {
    let (_root, key) = parse_resolved(&fde(fx, Sess::Id("sess-a"), &["resolve"]));
    crate::common::target_dir_of(&fx.e.state.path, key)
}

fn claim(fx: &Fx, s: Sess, req: &str) -> Output {
    fde(fx, s, &["run", "claim", "--req", req])
}

fn next_json(out: &Output) -> Value {
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|err| panic!("fde run next must print JSON ({err}): {}", show(out)))
}

fn list(v: &Value, which: &str) -> Vec<String> {
    v.get("parallel")
        .and_then(|p| p.get(which))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("parallel.{which} must be an array: {v}"))
        .iter()
        .map(|x| x.as_str().unwrap_or_default().to_string())
        .collect()
}

/// Seed a green record for `req` (the ratified fixture leaves everything red).
fn seed_green(fx: &Fx, req: &str) {
    let dir = target_dir(fx);
    let ledger_path = dir.join("evidence.json");
    let mut l: Value = match fs::read(&ledger_path) {
        Ok(b) => serde_json::from_slice(&b).unwrap(),
        Err(_) => json!({"schema": 3, "records": []}),
    };
    let rat: Value =
        serde_json::from_slice(&fs::read(dir.join("ratification.json")).unwrap()).unwrap();
    let head = git(fx.e.root(), &["rev-parse", "HEAD"]).trim().to_string();
    let dirty = !git(
        fx.e.root(),
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignored=no",
        ],
    )
    .trim()
    .is_empty();
    // Red-only: a requirement with a red record and no green one is in
    // phase `green` (awaiting its fix); a green record would make it `report`.
    {
        let (kind, exit_code) = ("red", 1);
        l["records"].as_array_mut().unwrap().push(json!({
            "fingerprint": rat["fingerprint"].as_str().unwrap(),
            "req": req, "kind": kind, "cmd": format!("test -f flag-{req}"),
            "exit_code": exit_code,
            "head": head,
            "dirty": dirty,
            "ratified_head": rat["head"].as_str().unwrap(),
            "confinement": "undetected",
        }));
    }
    fs::create_dir_all(&dir).unwrap();
    fs::write(&ledger_path, serde_json::to_vec_pretty(&l).unwrap()).unwrap();
}

#[test]
fn same_session_reclaim_is_idempotent() {
    let fx = ratified(&[("R1", "first"), ("R2", "second")]);
    must_ok(&claim(&fx, Sess::Id("sess-a"), "R1"), "first claim");
    must_ok(
        &claim(&fx, Sess::Id("sess-a"), "R1"),
        "same-session re-claim must be idempotent exit 0",
    );
    let other = claim(&fx, Sess::Id("sess-b"), "R1");
    assert_ne!(
        code(&other),
        Some(0),
        "R1 is still held by sess-a after the re-claim: {}",
        show(&other)
    );
}

#[test]
fn claim_is_refused_without_a_determinable_session_id() {
    let fx = ratified(&[("R1", "first"), ("R2", "second")]);
    must_ok(
        &claim(&fx, Sess::Id("sess-a"), "R2"),
        "premise: a claim with a session id works",
    );
    for (label, s) in [("removed", Sess::None), ("blank", Sess::Blank)] {
        let out = claim(&fx, s, "R1");
        assert_ne!(
            code(&out),
            Some(0),
            "claim with the session id {label} must be refused: {}",
            show(&out)
        );
    }
    // Nothing was recorded for R1 by the refused calls: another session can take it.
    must_ok(
        &claim(&fx, Sess::Id("sess-b"), "R1"),
        "a refused claim must leave R1 free for sess-b",
    );
}

#[test]
fn claim_of_a_non_requirement_is_refused() {
    let fx = ratified(&[("R1", "first")]);
    must_ok(
        &claim(&fx, Sess::Id("sess-a"), "R1"),
        "premise: claim of a ratified requirement works",
    );
    let out = claim(&fx, Sess::Id("sess-a"), "R9");
    assert_ne!(
        code(&out),
        Some(0),
        "R9 is not a ratified requirement: {}",
        show(&out)
    );
    let claims = fs::read_to_string(target_dir(&fx).join("claims.json")).unwrap_or_default();
    assert!(
        !claims.contains("R9"),
        "the refused id must not be recorded in claims.json: {claims}"
    );
    assert!(
        claims.contains("R1"),
        "premise: claims.json (A1) records the R1 lease: {claims:?}"
    );
}

#[test]
fn claim_on_an_unratified_target_is_refused() {
    let e = Engagement::new(&[("R1", "first")]);
    let fx = Fx {
        e,
        sm_home: TempPlace::new("sm-home"),
    };
    let spec = fx.e.spec_str().to_string();
    must_ok(
        &fde(&fx, Sess::Id("sess-a"), &["begin", "--spec", &spec]),
        "begin",
    );
    let out = claim(&fx, Sess::Id("sess-a"), "R1");
    assert_ne!(
        code(&out),
        Some(0),
        "the target is registered but not ratified: {}",
        show(&out)
    );
    // Ratify, then a different session claims: the refused call recorded nothing.
    must_ok(
        &fde(&fx, Sess::Id("sess-a"), &["ratify", "--spec", &spec]),
        "ratify",
    );
    must_ok(
        &claim(&fx, Sess::Id("sess-b"), "R1"),
        "after ratify R1 must be free: the unratified claim recorded nothing",
    );
    let again = claim(&fx, Sess::Id("sess-a"), "R1");
    assert_ne!(
        code(&again),
        Some(0),
        "sess-b now holds R1: {}",
        show(&again)
    );
    assert!(
        !stderr(&again).is_empty(),
        "a refusal must say why on stderr"
    );
}

#[test]
fn unreadable_claims_file_makes_run_next_undetermined_exit_2() {
    let fx = ratified(&[("R1", "first"), ("R2", "second")]);
    must_ok(
        &claim(&fx, Sess::Id("sess-a"), "R1"),
        "premise: claim creates claims.json",
    );
    let path = target_dir(&fx).join("claims.json");
    assert!(path.exists(), "premise: claims.json exists after a claim");
    fs::write(&path, b"{ this is not json").unwrap();
    for s in [Sess::Id("sess-b"), Sess::Id("sess-a"), Sess::None] {
        let out = fde(&fx, s, &["run", "next"]);
        assert_eq!(
            code(&out),
            Some(2),
            "corrupt claims.json => run next undetermined (exit 2): {}",
            show(&out)
        );
        let so = stdout(&out);
        assert!(
            !so.contains("\"phase\"") && !so.contains("\"parallel\""),
            "no unfiltered list may be printed on exit 2: {so}"
        );
    }
}

#[test]
fn holder_sees_own_claim_others_do_not_phase_and_requirements_unchanged() {
    let fx = ratified(&[("R1", "first"), ("R2", "second"), ("R3", "third")]);
    seed_green(&fx, "R3");
    let before = next_json(&fde(&fx, Sess::Id("sess-b"), &["run", "next"]));
    must_ok(&claim(&fx, Sess::Id("sess-a"), "R1"), "claim R1");
    must_ok(&claim(&fx, Sess::Id("sess-a"), "R3"), "claim R3");

    let mine = fde(&fx, Sess::Id("sess-a"), &["run", "next"]);
    must_ok(&mine, "run next by holder");
    let mine = next_json(&mine);
    assert!(list(&mine, "red").contains(&"R1".to_string()), "{mine}");
    assert!(list(&mine, "green").contains(&"R3".to_string()), "{mine}");

    let theirs = fde(&fx, Sess::Id("sess-b"), &["run", "next"]);
    must_ok(&theirs, "run next by other");
    let theirs = next_json(&theirs);
    assert!(
        !list(&theirs, "red").contains(&"R1".to_string()),
        "{theirs}"
    );
    assert!(list(&theirs, "red").contains(&"R2".to_string()), "{theirs}");
    assert!(
        !list(&theirs, "green").contains(&"R3".to_string()),
        "{theirs}"
    );
    for key in ["phase", "requirements"] {
        assert_eq!(
            theirs.get(key),
            before.get(key),
            "`{key}` must not change with claims: {theirs} vs {before}"
        );
        assert_eq!(theirs.get(key), mine.get(key), "`{key}` same for holder");
    }

    // A caller with no determinable session id is treated as "other".
    for s in [Sess::None, Sess::Blank] {
        let anon = fde(&fx, s, &["run", "next"]);
        must_ok(&anon, "run next by an anonymous caller");
        let anon = next_json(&anon);
        assert!(!list(&anon, "red").contains(&"R1".to_string()), "{anon}");
        assert!(!list(&anon, "green").contains(&"R3".to_string()), "{anon}");
    }
}
