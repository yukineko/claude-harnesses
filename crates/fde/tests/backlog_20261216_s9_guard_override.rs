// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog S9: a `kind = "guard"` requirement (regression guard, completed by PASS) has no
//! way to declare that another requirement intentionally changes its behaviour, so a new
//! request that contradicts an old guard stays contradictory in the spec. Expected after
//! the fix: a `[[requirement]]` may carry `overridden_by = ["R1"]` (ids of requirements
//! that intentionally change the guarded behaviour) and `override_note = "..."`.
//! `fde begin --spec` rejects with exit 2 and registers nothing when: an id in
//! `overridden_by` is not in the spec; it is a self reference; it is set on a requirement
//! that is not `kind = "guard"`; `override_note` is missing/empty while `overridden_by` is
//! present. A valid declaration registers, and `fde report` shows R2, R1 and the note.
//! The guard completion rule itself is not changed. `fde deliver` document display is
//! not covered here (fixture too heavy); only `fde report` is pinned.
//! Run: `cargo test -p fde --test backlog_20261216_s9_guard_override -- --ignored`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).

mod common;

use common::{code, show, stdout, Engagement};

const NOTE: &str = "R1 intentionally changes the guarded login behaviour";

/// R1 normal, R2 guard; `r2_extra` is inserted right after R2's statement line.
fn spec(r1_extra: &str, r2_extra: &str) -> String {
    format!(
        "[spec]\nid = \"s9-fixture\"\ntitle = \"s9 fixture\"\n\n\
         [[requirement]]\nid = \"R1\"\nstatement = \"new behaviour\"\n{r1_extra}\
         acceptance = [\"R1 acceptance\"]\n\n\
         [[requirement]]\nid = \"R2\"\nstatement = \"old behaviour guard\"\nkind = \"guard\"\n{r2_extra}\
         acceptance = [\"R2 acceptance\"]\n"
    )
}

fn begin_with(text: &str) -> (Engagement, std::process::Output) {
    let e = Engagement::new(&[("R1", "x"), ("R2", "y")]);
    std::fs::write(&e.spec, text).unwrap();
    let out = e.fde(&["begin", "--spec", e.spec_str()]);
    (e, out)
}

fn assert_rejected(text: &str, what: &str) {
    let (e, out) = begin_with(text);
    assert_eq!(code(&out), Some(2), "{what}: want exit 2: {}", show(&out));
    let st = e.fde(&["status"]);
    assert_ne!(
        code(&st),
        Some(0),
        "{what}: nothing may be registered: {}",
        show(&st)
    );
}

#[test]
#[ignore = "RED(7ec9ad4a): backlog 7ec9ad4a"]
fn valid_override_registers_and_report_shows_it() {
    let r2 = format!("overridden_by = [\"R1\"]\noverride_note = \"{NOTE}\"\n");
    let (e, out) = begin_with(&spec("", &r2));
    assert_eq!(code(&out), Some(0), "valid declaration must register: {}", show(&out));
    e.ratify();
    let rep = e.fde(&["report"]);
    let so = stdout(&rep);
    assert!(so.contains("R2"), "report must name guard R2: {so:?}");
    assert!(so.contains(NOTE), "report must show override_note: {so:?}");
    assert!(
        so.lines().any(|l| l.contains("R2") && l.contains("R1") && l.contains(NOTE))
            || so.contains("overridden_by"),
        "report must tie R2 to R1 and the note: {so:?}"
    );
}

#[test]
#[ignore = "RED(7ec9ad4a): backlog 7ec9ad4a"]
fn unknown_overrider_id_is_rejected() {
    let r2 = format!("overridden_by = [\"R9\"]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec("", &r2), "unknown id");
}

#[test]
#[ignore = "RED(7ec9ad4a): backlog 7ec9ad4a"]
fn self_reference_is_rejected() {
    let r2 = format!("overridden_by = [\"R2\"]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec("", &r2), "self reference");
}

#[test]
#[ignore = "RED(7ec9ad4a): backlog 7ec9ad4a"]
fn overridden_by_on_a_non_guard_is_rejected() {
    let r1 = format!("overridden_by = [\"R2\"]\noverride_note = \"{NOTE}\"\n");
    assert_rejected(&spec(&r1, ""), "non-guard");
}

#[test]
#[ignore = "RED(7ec9ad4a): backlog 7ec9ad4a"]
fn overridden_by_without_note_is_rejected() {
    assert_rejected(&spec("", "overridden_by = [\"R1\"]\n"), "missing note");
}

#[test]
#[ignore = "RED(7ec9ad4a): backlog 7ec9ad4a"]
fn overridden_by_with_empty_note_is_rejected() {
    assert_rejected(
        &spec("", "overridden_by = [\"R1\"]\noverride_note = \"\"\n"),
        "empty note",
    );
}
