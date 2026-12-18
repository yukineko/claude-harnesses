// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog S5 (fail-open): the spec's type assumption written as prose
//! ("課題の種類は type: web として扱う。", what `specforge draft --assume` emits)
//! is not read as a kind by `strip_prefix("type:")`, so the smoke requirement is
//! silently dropped and `fde report` can exit 0.
//!
//! Contract under test (after the fix): an assumption whose statement CONTAINS
//! `type:` but is not the canonical form (the whole statement is `type: <kind>`),
//! or that has several canonical forms / an unknown kind, makes `fde begin` exit 2
//! (cannot determine, reason on stderr) and register NOTHING. Exactly one canonical
//! form, or no `type:` assumption at all, behaves as today.
//!
//! `fde intake` keeps exit 1 for the prose case (regression guard below; spec A4).

mod common;
mod stage3_p8_support;

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;

use common::{code, show, snapshot_files, stderr, Engagement};
use stage3_p8_support::{run, Stub, TASK};

fn assumption(id: &str, statement: &str) -> String {
    format!(
        "\n[[assumption]]\nid = \"{id}\"\nstatement = \"{statement}\"\nbasis = \"s5 fixture\"\nreversible = true\nblocking = false\n"
    )
}

fn spec_with(extra: &str) -> Engagement {
    let e = Engagement::new(&[("R1", "first")]);
    let base = fs::read_to_string(&e.spec).unwrap();
    fs::write(&e.spec, format!("{base}{extra}")).unwrap();
    e
}

fn begin(e: &Engagement) -> std::process::Output {
    e.fde(&["begin", "--spec", e.spec_str()])
}

#[test]
fn prose_type_assumption_makes_begin_exit_2_and_register_nothing() {
    let e = spec_with(&assumption("A1", "課題の種類は type: web として扱う。"));
    let before = snapshot_files(&e.state.path);
    let out = begin(&e);
    assert_eq!(
        code(&out),
        Some(2),
        "prose `type:` assumption (no canonical form) must make begin exit 2 (cannot determine): {}",
        show(&out)
    );
    assert!(
        !stderr(&out).trim().is_empty(),
        "the refusal must state its reason on stderr: {}",
        show(&out)
    );
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "a refused begin must register nothing (state dir unchanged)"
    );
}

/// Control (passes today): exactly one canonical `type: web` still registers.
#[test]
fn single_canonical_type_assumption_begin_succeeds() {
    let e = spec_with(&assumption("A1", "type: web"));
    let out = begin(&e);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
}

/// Control (passes today): no `type:` assumption at all still registers.
#[test]
fn no_type_assumption_begin_succeeds() {
    let e = spec_with(&assumption("A1", "ordinary assumption without the keyword"));
    let out = begin(&e);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
}

fn assert_begin_refused_registers_nothing(e: &Engagement, what: &str) {
    let before = snapshot_files(&e.state.path);
    let out = begin(e);
    assert_eq!(
        code(&out),
        Some(2),
        "{what}: begin must exit 2: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).trim().is_empty(),
        "{what}: the refusal must state its reason on stderr: {}",
        show(&out)
    );
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "{what}: a refused begin must register nothing"
    );
}

#[test]
fn two_canonical_type_assumptions_make_begin_exit_2_and_register_nothing() {
    let e = spec_with(&format!(
        "{}{}",
        assumption("A1", "type: web"),
        assumption("A2", "type: new")
    ));
    assert_begin_refused_registers_nothing(&e, "two canonical type assumptions");
}

#[test]
fn unknown_type_kind_makes_begin_exit_2_and_register_nothing() {
    let e = spec_with(&assumption("A1", "type: foo"));
    assert_begin_refused_registers_nothing(&e, "unknown kind `type: foo`");
}

#[test]
fn canonical_plus_prose_type_assumption_makes_begin_exit_2_and_register_nothing() {
    let e = spec_with(&format!(
        "{}{}",
        assumption("A1", "type: web"),
        assumption("A2", "課題の種類は type: web として扱う。")
    ));
    assert_begin_refused_registers_nothing(&e, "one canonical + a prose `type:` assumption");
}

/// Regression guard (passes today, must keep passing): `fde intake` already refuses
/// the prose assumption with exit 1 and registers/claims nothing.
#[test]
fn prose_type_assumption_intake_stays_exit_1_and_registers_nothing() {
    let e = spec_with(&assumption("A1", "課題の種類は type: web として扱う。"));
    let s = Stub::new();
    s.next_returns(TASK);
    let before = snapshot_files(&e.state.path);
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(
        code(&out),
        Some(1),
        "intake must stay exit 1: {}",
        show(&out)
    );
    assert!(
        !stderr(&out).trim().is_empty(),
        "the refusal must state its reason on stderr: {}",
        show(&out)
    );
    assert!(s.claimed().is_empty(), "nothing may be claimed");
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "a refused intake must register nothing"
    );
}

/// SKILL.md must spell out the canonical form: the whole statement is `type: <kind>`.
#[test]
fn fde_skill_documents_the_canonical_type_form() {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/fde/SKILL.md");
    let md = skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("{} must exist: {e}", p.display())),
    );
    let ok = md
        .lines()
        .any(|l| l.contains("正規形") && l.contains("type: web") && l.contains("statement 全体"));
    assert!(
        ok,
        "skills/fde/SKILL.md must name the 正規形 (statement 全体が `type: <kind>`) with an example such as `type: web` on one line"
    );
}
