// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! User ruling 2026-12-28 (AskUserQuestion 「Ask まで進める」, then amended:
//! 「彫りなおす必要があると判定するなら彫りなおせばいい。聞かなくていい」).
//!
//! (b) `fde stop-gate` must not allow a registered driver's stop merely
//!     because the queue is empty: it blocks until the charter-refill step was
//!     performed.
//! (a) loop SKILL 3-1b: a not-clear charter is re-carved by the loop itself and
//!     recorded with `fde decide`; it neither asks nor goes to Step 4.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)); the
//! implementer must not edit these tests to pass.
//!
//! # DESIGN ASSUMPTION for the implementer (the simplest observable design)
//!
//! "Refill performed" is observed through a per-session refill record:
//!
//!   `<FDE_STATE_DIR>/charter-refill/<session_id>.json`
//!   `{"result": R, "charter": C}`
//!
//! written by `fde spec refill --record` (session id from the stop-gate /
//! hook environment; the tests below write the file directly, so the file
//! shape IS the contract; the writer command's name is not pinned here).
//! `stop-gate` does not run `compass`; the loop writes the record after 3-1b.
//!
//!   R = "produced"          refill emitted want/spec lines      -> allow
//!   R = "nothing_to_refill" and C = "clear"                     -> allow
//!   R = "nothing_to_refill" and C = "not_clear"                 -> block, names "re-carve"
//!   R = "needs_recarve"     (compass said not clear)            -> block, names "re-carve"
//!   R = "recarved"          (re-carved, refill not redone yet)  -> block, names refill
//!   R = "undetermined"      (`fde spec refill` exit 2)          -> block
//!   missing / unreadable / garbage record                       -> block (fail closed)
//!
//! The block applies only when the P-driver predicate found the queue empty
//! (live-or-stale registered driver, `backlog next` -> "no pending tasks").
//! An explicit user stop keeps the existing exemption (visible allow).
//!
//! What this does NOT prove: that the loop actually writes the record, that a
//! record is fresh (staleness across cycles is not pinned), that the stop-gate
//! with a non-empty queue behaves unchanged (covered by stage3_p4_stop_gate),
//! or that the SKILL prose is followed; the SKILL test only pins strings.

mod stage3_p4_support;

use serde_json::json;
use stage3_p4_support::*;
use std::fs;
use std::path::PathBuf;

fn empty_queue_driver(f: &Fixture) {
    f.register(&f.session);
    f.status_live(&f.session);
    f.next_none();
    f.claims_empty();
    f.circuit_continue();
}

fn record_path(f: &Fixture) -> PathBuf {
    f.state
        .join("charter-refill")
        .join(format!("{}.json", f.session))
}

fn write_record(f: &Fixture, body: &str) {
    let p = record_path(f);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// SHA-256 (lowercase hex) of tasks.toml bytes ++ wants.toml bytes (missing
/// file = empty), the store fingerprint contract of the freshness follow-up.
fn fingerprint(f: &Fixture) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for n in ["tasks.toml", "wants.toml"] {
        if let Ok(b) = fs::read(f.project.join(".backlog").join(n)) {
            h.update(b);
        }
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

fn record(f: &Fixture, result: &str, charter: &str) {
    write_record(
        f,
        &json!({"result": result, "charter": charter, "store_fingerprint": fingerprint(f)})
            .to_string(),
    );
}

#[test]
fn empty_queue_without_refill_record_blocks_naming_charter_refill() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    let o = f.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(
        r.contains("charter") && r.contains("refill"),
        "block must name the charter refill step; got: {r}"
    );
}

#[test]
fn nothing_to_refill_with_clear_charter_allows() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "nothing_to_refill", "clear");
    f.run(false).assert_allow();
}

#[test]
fn produced_refill_allows_at_p_driver() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "produced", "clear");
    f.run(false).assert_allow();
}

#[test]
fn needs_recarve_blocks_naming_recarve_not_ask() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "needs_recarve", "not_clear");
    let o = f.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(r.contains("re-carve"), "must name re-carve; got: {r}");
    assert!(
        !r.contains("AskUserQuestion"),
        "the user ruled the loop re-carves itself, not asks; got: {r}"
    );
}

#[test]
fn nothing_to_refill_with_not_clear_charter_blocks_naming_recarve() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "nothing_to_refill", "not_clear");
    let o = f.run(false);
    o.assert_block();
    assert!(o.reason().contains("re-carve"), "got: {}", o.reason());
}

#[test]
fn recarved_but_refill_not_redone_blocks_naming_refill() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "recarved", "clear");
    let o = f.run(false);
    o.assert_block();
    assert!(o.reason().contains("refill"), "got: {}", o.reason());
}

#[test]
fn undetermined_refill_blocks() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "undetermined", "clear");
    f.run(false).assert_block();
}

#[test]
fn garbage_record_blocks_fail_closed() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    write_record(&f, "{not json");
    f.run(false).assert_block();
}

#[test]
fn record_of_another_session_does_not_count() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    let p = f
        .state
        .join("charter-refill")
        .join(format!("{OTHER_SESSION}.json"));
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(
        p,
        json!({"result": "nothing_to_refill", "charter": "clear"}).to_string(),
    )
    .unwrap();
    f.run(false).assert_block();
}

#[test]
fn explicit_user_stop_still_allows_without_refill_record() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    let line = json!({
        "type": "user",
        "origin": { "kind": "human" },
        "promptSource": "typed",
        "message": { "role": "user", "content": "きりのいいところで止めて" }
    })
    .to_string();
    fs::write(&f.transcript, line + "\n").unwrap();
    f.run(false).assert_allow();
}

// ---- freshness: the record is bound to the queue state it was taken in -------
//
// Contract: the record carries `store_fingerprint` = SHA-256 (lowercase hex) of
// the bytes of `<project>/.backlog/tasks.toml` followed by `.backlog/wants.toml`
// (a missing file counts as empty) at record time; stop-gate recomputes it and a
// mismatch is stale -> block naming "refill" and "stale".
// DOES NOT PROVE: how the gate locates the repo for a linked worktree, or the
// hex case (lowercase is assumed).

fn backlog_file(f: &Fixture, name: &str, body: &str) {
    let d = f.project.join(".backlog");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join(name), body).unwrap();
}

fn assert_stale_block(f: &Fixture) {
    let o = f.run(false);
    o.assert_block();
    let r = o.reason();
    assert!(
        r.contains("refill") && r.contains("stale"),
        "must name a stale refill; got: {r}"
    );
}

#[test]
fn fresh_produced_record_allows() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    backlog_file(&f, "tasks.toml", "# t\n");
    record(&f, "produced", "clear");
    f.run(false).assert_allow();
}

#[test]
fn tasks_toml_changed_since_record_is_stale() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    backlog_file(&f, "tasks.toml", "# t\n");
    record(&f, "produced", "clear");
    backlog_file(&f, "tasks.toml", "# t changed\n");
    assert_stale_block(&f);
}

#[test]
fn wants_toml_changed_since_record_is_stale() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "produced", "clear");
    backlog_file(&f, "wants.toml", "# w appeared\n");
    assert_stale_block(&f);
}

#[test]
fn record_without_store_fingerprint_is_stale() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    write_record(&f, r#"{"result":"produced","charter":"clear"}"#);
    assert_stale_block(&f);
}

#[test]
fn unreadable_store_blocks() {
    let f = Fixture::new();
    empty_queue_driver(&f);
    record(&f, "produced", "clear");
    // tasks.toml as a directory: unreadable as a file, so no fingerprint.
    fs::create_dir_all(f.project.join(".backlog").join("tasks.toml")).unwrap();
    f.run(false).assert_block();
}

// ---- (a) loop SKILL 3-1b ------------------------------------------------------

const REL: &str = "crates/fde/skills/loop/SKILL.md";

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(REL);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn section_3_1b() -> String {
    let mut out = String::new();
    let mut open = false;
    for line in skill().lines() {
        if line.starts_with("### 3-1b") {
            open = true;
        } else if open && (line.starts_with("### ") || line.starts_with("## ")) {
            break;
        }
        if open {
            out.push_str(line);
            out.push('\n');
        }
    }
    assert!(!out.is_empty(), "{REL}: no `### 3-1b` section");
    out
}

fn not_clear_bullet() -> String {
    section_3_1b()
        .lines()
        .find(|l| l.contains("clear でない"))
        .unwrap_or_else(|| panic!("3-1b has no bullet about a charter that is not clear"))
        .to_owned()
}

#[test]
fn skill_3_1b_not_clear_recarves_and_records_decision() {
    let b = not_clear_bullet();
    assert!(
        b.contains("彫り直") || b.contains("彫りなお"),
        "not-clear bullet must say the loop re-carves the charter; got: {b}"
    );
    assert!(
        section_3_1b().contains("fde decide"),
        "3-1b must record the re-carve with `fde decide`"
    );
    assert!(
        section_3_1b().contains("worktree"),
        "3-1b must say the re-carve is done from a linked worktree"
    );
}

#[test]
fn skill_3_1b_not_clear_neither_asks_nor_goes_to_step_4() {
    let b = not_clear_bullet();
    assert!(!b.contains("AskUserQuestion"), "must not ask; got: {b}");
    assert!(
        !b.contains("Step 4"),
        "must not go to Step 4 when the charter is not clear; got: {b}"
    );
    assert!(
        !b.contains("自答しない"),
        "the old 'do not self-answer the re-carve' rule is overruled; got: {b}"
    );
}

#[test]
fn skill_3_1b_writes_the_refill_record() {
    assert!(
        section_3_1b().contains("--record"),
        "3-1b must tell the loop to record the refill (`fde spec refill --record`)"
    );
}
