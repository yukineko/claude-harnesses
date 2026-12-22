// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! autonomy-enforce-1 R5: `fde pending add|list|resolve` and the lowest-priority P-pending
//! in `fde stop-gate`.
//!
//! * `add` without a non-empty `--need` exits 1 and writes nothing;
//! * add -> list -> resolve round trip changes what `list` shows;
//! * two unresolved pendings + Stop (no background_tasks) -> block, reason has both
//!   questions and both needs; the second Stop of the same session with the same list is
//!   an allow whatever `stop_hook_active` says; adding one more pending blocks again;
//! * a state where P-report blocks keeps only the existing reason (no pending text);
//! * background_tasks >= 1 never makes P-pending block.
//!
//! This test does NOT prove: the exact block-reason wording beyond containing every
//! question and need; the id format printed by `add` (it is read leniently: the first
//! token of stdout made of >= 4 `[0-9a-zA-Z-]` chars that `list` also shows); cross-session
//! exclusive locking; the "4 questions at a time" instruction text; the unreadable /
//! unwritable pending or marker file path (systemMessage instead of block); that a
//! resolved pending list (all resolved) allows; that a P-driver / P-branch block also
//! suppresses P-pending (only P-report is exercised); the marker file's name or format;
//! a different session id receiving its own first block.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod common;
mod stage3_p4_support;

use std::fs;
use std::process::{Command, Output};

use common::{code, show, Engagement, TEST_SESSION_ID};
use serde_json::{json, Value};
use stage3_p4_support::Fixture;

const Q1: &str = "q-first-which-db-k4j";
const N1: &str = "need-first-prod-dsn-m8p";
const Q2: &str = "q-second-which-region-t2v";
const N2: &str = "need-second-region-list-r6c";
const Q3: &str = "q-third-which-tier-h3d";
const N3: &str = "need-third-tier-name-y9b";

fn fde_pending(f: &Fixture, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .arg("pending")
        .args(args)
        .current_dir(&f.project)
        .env("HOME", &f.home)
        .env("HARNESS_SANDBOX_HOME", &f.home)
        .env("XDG_STATE_HOME", f.home.join(".local/state"))
        .env("XDG_CONFIG_HOME", f.home.join(".config"))
        .env("XDG_DATA_HOME", f.home.join(".local/share"))
        .env("CLAUDE_CONFIG_DIR", f.home.join(".claude"))
        .env("CLAUDE_CODE_SESSION_ID", &f.session)
        .env("FDE_STATE_DIR", &f.state)
        .env("PATH", "/usr/bin:/bin")
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .output()
        .expect("spawn fde pending")
}

fn out_text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn add(f: &Fixture, q: &str, need: &str) -> Output {
    let o = fde_pending(f, &["add", "--question", q, "--need", need]);
    assert_eq!(code(&o), Some(0), "pending add: {}", show(&o));
    o
}

fn list(f: &Fixture) -> String {
    let o = fde_pending(f, &["list"]);
    assert_eq!(code(&o), Some(0), "pending list: {}", show(&o));
    out_text(&o)
}

fn state_files(f: &Fixture) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(&f.state)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn bg(mut p: Value, n: usize) -> Value {
    let tasks: Vec<Value> = (0..n)
        .map(|i| json!({"id": format!("bg{i}"), "type": "shell", "status": "running"}))
        .collect();
    p["background_tasks"] = json!(tasks);
    p
}

/// A token of `add`'s stdout that `list` shows too: the pending id.
fn id_of(add_out: &Output, list_text: &str) -> String {
    out_text(add_out)
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .find(|t| t.len() >= 4 && list_text.contains(*t) && *t != "pending")
        .unwrap_or_else(|| {
            panic!(
                "no id-like token of add stdout appears in list\nadd: {}\nlist: {list_text}",
                show(add_out)
            )
        })
        .to_string()
}

#[test]
fn r5_add_with_empty_or_missing_need_exits_1_and_writes_nothing() {
    let f = Fixture::new();
    let before = state_files(&f);
    for args in [
        vec!["add", "--question", Q1, "--need", ""],
        vec!["add", "--question", Q1, "--need", "   "],
        vec!["add", "--question", Q1],
    ] {
        let o = fde_pending(&f, &args);
        assert_eq!(code(&o), Some(1), "{args:?}: {}", show(&o));
    }
    assert_eq!(state_files(&f), before, "nothing was written");
    let l = list(&f);
    assert!(!l.contains(Q1), "rejected add left no pending: {l}");
}

#[test]
fn r5_add_list_resolve_round_trip() {
    let f = Fixture::new();
    let a1 = add(&f, Q1, N1);
    let _a2 = add(&f, Q2, N2);
    let l = list(&f);
    for n in [Q1, N1, Q2, N2] {
        assert!(l.contains(n), "list shows {n}: {l}");
    }
    let id = id_of(&a1, &l);
    let r = fde_pending(&f, &["resolve", &id, "--answer", "answer-zz1"]);
    assert_eq!(code(&r), Some(0), "resolve: {}", show(&r));
    let l2 = list(&f);
    assert!(!l2.contains(Q1), "resolved pending is gone from list: {l2}");
    assert!(l2.contains(Q2), "the other stays: {l2}");
}

#[test]
fn r5_two_pendings_block_once_per_list_and_again_after_a_change() {
    let f = Fixture::new();
    f.run(false).assert_allow(); // precondition: with no pending the stop is an allow
    add(&f, Q1, N1);
    add(&f, Q2, N2);

    let first = f.run(false);
    first.assert_block();
    let reason = first.reason();
    for n in [Q1, N1, Q2, N2] {
        assert!(reason.contains(n), "reason lists {n}\n{}", first.dbg());
    }

    // Same session, same list: allow, whatever stop_hook_active says.
    f.run(false).assert_allow();
    f.run(true).assert_allow();

    // The list changed: one more block, listing the new item.
    add(&f, Q3, N3);
    let again = f.run(false);
    again.assert_block();
    assert!(again.reason().contains(Q3), "{}", again.dbg());
    assert!(again.reason().contains(N3), "{}", again.dbg());
    f.run(false).assert_allow();
}

#[test]
fn r5_p_report_block_shows_only_its_own_reason() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let cmd = format!("test -f {}", e.spec_dir.path.join("flag-R1").display());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED R1: {}", show(&red));

    let mut f = Fixture::for_session(TEST_SESSION_ID);
    f.state = e.state.path.clone();

    let before = f.run(false);
    before.assert_block(); // precondition: P-report blocks this state
    let base_reason = before.reason();
    assert!(!base_reason.contains(Q1), "{}", before.dbg());

    add(&f, Q1, N1);
    let o = f.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(
        !r.contains(Q1) && !r.contains(N1),
        "P-pending text must not appear under another block\n{}",
        o.dbg()
    );
    assert_eq!(r, base_reason, "only the existing reason is shown");
}

#[test]
fn r5_background_tasks_never_make_p_pending_block() {
    let f = Fixture::new();
    add(&f, Q1, N1);
    add(&f, Q2, N2);
    let o = f.run_with_payload(&bg(f.payload(false), 1));
    o.assert_allow();
    assert!(
        !o.reason().contains(Q1),
        "no pending text with background tasks\n{}",
        o.dbg()
    );
}
