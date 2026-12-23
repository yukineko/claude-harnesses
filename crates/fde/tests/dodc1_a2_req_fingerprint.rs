// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want a4aec83a, DoD-C1 residual of design A2. docs/DESIGN-client-delivery.md:
//!
//! > - **A2** 変更要求・反復: spec の版管理。要件ごとの fingerprint を持ち、変更のない要件の
//! >   evidence は再批准後も有効。差分要件だけ RED→GREEN をやり直す。
//!
//! What exists today (observed before writing this): ratification.json already
//! holds per-requirement 64-hex fingerprints, `evidence/carry.rs` carries the RED
//! records of unchanged requirements across a re-ratification, and `fde deliver`
//! prints the mark `引き継ぎ (批准 <fp> の失敗記録)` after a carried RED's EV id
//! (traceability.csv column `引き継ぎ`, tests/deliver4_carry_marks.rs). What is
//! missing: the delivered documents carry only the whole-spec fingerprint
//! (test-spec.md 「仕様 fingerprint (sha256 の全 64 桁)」); the csv id column is
//! the bare `R<n>`, test-spec.md headings are `### SPEC-<fp12>-R<n>`; no
//! per-requirement fingerprint is printed.
//!
//! Pinned (reversible details; the reading is the test author's):
//!  1. traceability.csv has a column headed exactly `要件fingerprint`; every data
//!     row holds the full 64-hex fingerprint of its requirement, which is not the
//!     whole-spec fingerprint and is one of the 64-hex values of ratification.json.
//!     test-spec.md prints that same value in the requirement's `### <id>` section.
//!  2. It is stable when another requirement's text changes (re-ratify after
//!     editing R2: R1's value is unchanged) and changes with the requirement's
//!     own text (R2's value differs).
//!  3. After that re-ratification, R1's row shows its RED as carried from the
//!     earlier ratification (`引き継ぎ` cell names the old whole-spec fp) and R2's
//!     row has no such mark (its RED/GREEN were redone).
//! Items 1 and 2 are RED today (no such column). Item 3 is a GREEN guard on the
//! existing mechanism (it only needs the old mechanism, not the new column).
//! Only Mode::Plain is exercised.
//! Run: `cargo test -p fde --test dodc1_a2_req_fingerprint`.

mod change_support;
mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;

use change_support::*;
use common::{code, show};
use deliver_support::{docs, out_dir, req_section, Docs};

const COL: &str = "要件fingerprint";
const CARRY_COL: &str = "引き継ぎ";

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn deliver_docs(ch: &Ch) -> Docs {
    let od = out_dir();
    let out = ch.fde(&["deliver", "--out", od.path.to_str().unwrap()]);
    assert_eq!(code(&out), Some(0), "premise: deliver: {}", show(&out));
    docs(&od.path)
}

/// R1, R2 each RED then GREEN, delivered.
fn before() -> (Ch, Docs) {
    let spec = Spec::std();
    let ch = Ch::new(Mode::Plain, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let d = deliver_docs(&ch);
    (ch, d)
}

/// `before()`, then only R2's statement is edited and re-ratified; R2 is redone,
/// R1 only gets a GREEN with its old CMD (its RED is carried).
fn after() -> (Ch, Docs, String) {
    let ch = Ch::new(Mode::Plain, &Spec::std());
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let old_fp = ch.spec_fp();
    ch.set_spec(&Spec::std().set_statement("R2", "secondd"));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
    ch.commit("edit R2");
    ch.done("R2", "R2-b");
    ch.seed("green", "R1", &ch.cmd("R1-a"));
    let d = deliver_docs(&ch);
    (ch, d, old_fp)
}

fn col(d: &Docs, name: &str) -> usize {
    let rows = d.rows();
    rows[0]
        .iter()
        .position(|c| c == name)
        .unwrap_or_else(|| panic!("no csv column {name:?}; header: {:?}", rows[0]))
}

/// (id, cell of column `name`) of every data row whose id ends with `-<req>`.
fn cells_of(d: &Docs, req: &str, name: &str) -> Vec<(String, String)> {
    let c = col(d, name);
    let v: Vec<_> = d
        .rows()
        .iter()
        .skip(1)
        .filter(|r| r[0] == req)
        .map(|r| (r[0].clone(), r[c].clone()))
        .collect();
    assert!(!v.is_empty(), "no csv row for {req}: {:?}", d.rows());
    v
}

fn req_fp(d: &Docs, req: &str) -> String {
    let v = cells_of(d, req, COL);
    let first = v[0].1.clone();
    assert!(
        v.iter().all(|(_, c)| *c == first),
        "all rows of {req} carry one fingerprint: {v:?}"
    );
    first
}

#[test]
fn csv_has_a_full_per_requirement_fingerprint_column() {
    let (ch, d) = before();
    let whole = ch.spec_fp();
    let rat = hex64_paths(&ch.ratification());
    for req in ["R1", "R2"] {
        for (id, cell) in cells_of(&d, req, COL) {
            assert!(
                is_hex64(&cell),
                "{id}: {COL} is a full 64-hex, got {cell:?}"
            );
            assert_ne!(cell, whole, "{id}: not the whole-spec fingerprint");
            assert!(
                rat.values().any(|v| *v == cell),
                "{id}: {cell} is a value ratification.json holds"
            );
        }
    }
    assert_ne!(req_fp(&d, "R1"), req_fp(&d, "R2"), "different requirements");
}

#[test]
fn test_spec_lists_the_fingerprint_in_each_requirement_section() {
    let (_, d) = before();
    for req in ["R1", "R2"] {
        let fp = req_fp(&d, req);
        let id = d
            .spec_md
            .lines()
            .find(|l| l.starts_with("### ") && l.ends_with(req))
            .unwrap_or_else(|| panic!("no ### heading for {req} in:\n{}", d.spec_md))[4..]
            .to_string();
        let sec = req_section(&d.spec_md, &id);
        assert!(
            sec.contains(&fp),
            "test-spec.md section {id} prints {fp}:\n{sec}"
        );
    }
}

#[test]
fn per_requirement_fingerprint_is_stable_across_an_unrelated_change() {
    let (_, d0) = before();
    let (_, d1, _) = after();
    assert_eq!(
        req_fp(&d0, "R1"),
        req_fp(&d1, "R1"),
        "R1's text is unchanged: its fingerprint is unchanged"
    );
    assert_ne!(
        req_fp(&d0, "R2"),
        req_fp(&d1, "R2"),
        "R2's text changed: its fingerprint changed"
    );
}

#[test]
fn guard_after_reratification_only_the_unchanged_requirement_shows_carried_evidence() {
    let (_, d, old_fp) = after();
    let r1 = cells_of(&d, "R1", CARRY_COL);
    assert!(
        r1.iter().any(|(_, c)| {
            c.strip_prefix("引き継ぎ (批准 ")
                .and_then(|t| t.split(' ').next())
                .is_some_and(|fp| fp.len() >= 8 && old_fp.starts_with(fp))
        }),
        "R1's RED is shown as carried from the earlier ratification {old_fp}: {r1:?}"
    );
    let r2 = cells_of(&d, "R2", CARRY_COL);
    assert!(
        r2.iter().all(|(_, c)| c.is_empty()),
        "R2 was re-verified, nothing of it is carried: {r2:?}"
    );
}
