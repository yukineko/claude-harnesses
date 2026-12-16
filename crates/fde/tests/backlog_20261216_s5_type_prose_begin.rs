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
//! NOT proven: `fde intake` (already refuses a missing type with exit 1).

mod common;

use std::fs;

use common::{code, show, snapshot_files, stderr, Engagement};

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
#[ignore = "RED(backlog:S5): type: を含むが正規形でない仮定（散文）を begin が黙って通す（exit 0）。exit 2 で拒否すべき"]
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
