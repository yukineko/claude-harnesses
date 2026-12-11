// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R1 of spec fde-change: every requirement has a fingerprint over its whole
//! parsed table (plus the assumptions it declares); against the previous
//! ratification a requirement is unchanged only when the id exists in both and
//! the fingerprints are equal. Run: `cargo test -p fde --test change_fingerprint`.
//!
//! The classification is read from the STDOUT of `fde ratify`, never from the
//! ledger or ratification.json (spec). Every fixture first gives each
//! requirement a RED and a GREEN (so "unchanged (carried over)" is true and
//! checkable), ratifies, edits the spec file and re-ratifies through plain
//! `fde ratify`.
//!
//! Controls (pass before the implementation): a comment/blank line, reordered
//! requirements and identical bytes report no requirement change and carry
//! nothing; everything else here fails now because `fde ratify` prints nothing.
//!
//! Readings: see `change_support` (the classification line carries the id as a
//! whole word and the spec's phrase). A requirement key "that cannot be read as
//! a value" cannot be produced through a TOML parser, so it is not tested.

mod change_support;
mod common;
mod deliver_support;

use change_support::*;
use common::{code, show, stdout};

const IDS: [&str; 4] = ["R1", "R2", "R3", "R4"];

/// A ratified target whose requirements all have RED and GREEN.
fn done(spec: &Spec) -> Ch {
    let ch = Ch::new(Mode::Plain, spec);
    for r in &spec.reqs {
        ch.done(&r.id, &format!("{}-v1", r.id));
    }
    ch
}

/// Edit the spec file and ratify again; asserts exit 0; returns the stdout.
fn reratify(ch: &Ch, spec: &Spec) -> String {
    ch.set_spec(spec);
    let before = ch.ledger_bytes();
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
    assert_eq!(
        ch.ledger_bytes(),
        before,
        "the ledger is not rewritten by a ratification"
    );
    stdout(&out)
}

fn expect(
    m: &std::collections::BTreeMap<String, Class>,
    id: &str,
    c: Class,
    p: &mut Vec<String>,
    out: &str,
) {
    if m.get(id) != Some(&c) {
        p.push(format!(
            "{id}: expected {c:?}, got {:?}; stdout: {out:?}",
            m.get(id)
        ));
    }
}

#[test]
fn one_character_of_r1_is_changed_and_r2_is_carried() {
    let spec = Spec::std();
    let ch = done(&spec);
    let out = reratify(&ch, &spec.clone().set_statement("R1", "firsT"));
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    expect(&m, "R1", Class::Changed, &mut p, &out);
    expect(&m, "R2", Class::Carried, &mut p, &out);
    assert_no_problems(p);
}

#[test]
fn a_comment_or_blank_line_changes_no_requirement_and_carries_nothing() {
    // Control (passes today): the bytes differ, no requirement does.
    let spec = Spec::std();
    let ch = done(&spec);
    let mut edited = spec.clone();
    edited.tail = "\n\n# a comment between and after the tables\n\n".into();
    let out = reratify(&ch, &edited);
    assert!(
        nothing_reported(&out),
        "no requirement change may be reported: {out:?}"
    );
    let v = ch.verify();
    assert!(
        names_unmeasured(&v, "R1") && names_unmeasured(&v, "R2"),
        "nothing carried: the evidence is discarded as for the same spec: {}",
        show(&v)
    );
    let r = ch.report();
    assert!(stdout(&r).contains("ignored: 4 record(s)"), "{}", show(&r));
}

#[test]
fn reordered_requirements_are_all_unchanged_and_nothing_is_carried() {
    // Control (passes today).
    let spec = Spec::std();
    let ch = done(&spec);
    let out = reratify(&ch, &spec.clone().reversed());
    assert!(
        nothing_reported(&out),
        "no requirement change may be reported: {out:?}"
    );
    let v = ch.verify();
    assert!(
        names_unmeasured(&v, "R1") && names_unmeasured(&v, "R2"),
        "{}",
        show(&v)
    );
}

#[test]
fn identical_bytes_report_no_change_and_carry_nothing() {
    // Control (passes today): same bytes, same HEAD keep the records counting.
    let spec = Spec::std();
    let ch = done(&spec);
    let out = reratify(&ch, &spec);
    assert!(nothing_reported(&out), "{out:?}");
    let v = ch.verify();
    assert_eq!(
        code(&v),
        Some(0),
        "the same bytes at the same HEAD keep the evidence: {}",
        show(&v)
    );
}

#[test]
fn removed_and_added_requirements_are_reported() {
    let spec = Spec::with(&[("R1", "one"), ("R2", "two"), ("R3", "three")]);
    let ch = done(&spec);
    let out = reratify(&ch, &spec.clone().remove("R1").add("R4", "four"));
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    expect(&m, "R1", Class::Removed, &mut p, &out);
    expect(&m, "R4", Class::Added, &mut p, &out);
    expect(&m, "R2", Class::Carried, &mut p, &out);
    expect(&m, "R3", Class::Carried, &mut p, &out);
    assert_no_problems(p);
}

#[test]
fn an_assumption_edit_changes_only_the_requirement_that_lists_it() {
    let spec = Spec::with(&[("R1", "one"), ("R2", "two"), ("R3", "three")])
        .add_assumption("A2", "single user")
        .declare("R1", &["A2"])
        .declare("R2", &["A1"])
        .declare("R3", &["A2"]);
    let ch = done(&spec);
    let out = reratify(
        &ch,
        &spec
            .clone()
            .edit_assumption("A1", "input is UTF-8 or Latin-1"),
    );
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    expect(&m, "R2", Class::Changed, &mut p, &out);
    expect(&m, "R3", Class::Carried, &mut p, &out);
    expect(&m, "R1", Class::Carried, &mut p, &out);
    assert_no_problems(p);
}

#[test]
fn without_assumptions_fields_an_assumption_edit_changes_every_requirement() {
    let spec = Spec::with(&[("R1", "one"), ("R2", "two"), ("R3", "three")]);
    let ch = done(&spec);
    let out = reratify(
        &ch,
        &spec
            .clone()
            .edit_assumption("A1", "input is UTF-8 or Latin-1"),
    );
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    for id in ["R1", "R2", "R3"] {
        expect(&m, id, Class::Changed, &mut p, &out);
    }
    assert_no_problems(p);
}

#[test]
fn a_listed_assumption_id_that_names_nothing_makes_the_requirement_changed() {
    // R2 lists A9 (no such assumption) in BOTH specs; only R1 is edited.
    let dangling = Spec::std().declare("R1", &["A1"]).declare("R2", &["A9"]);
    let ch = done(&dangling);
    let out = reratify(&ch, &dangling.clone().set_statement("R1", "firsT"));
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    expect(&m, "R1", Class::Changed, &mut p, &out);
    expect(&m, "R2", Class::Changed, &mut p, &out);
    assert_no_problems(p);
    // Twin: the same spec with R2 listing a real assumption is carried.
    let real = Spec::std().declare("R1", &["A1"]).declare("R2", &["A1"]);
    let ch2 = done(&real);
    let out2 = reratify(&ch2, &real.clone().set_statement("R1", "firsT"));
    let m2 = classify(&out2, &IDS);
    let mut p2 = Vec::new();
    expect(&m2, "R2", Class::Carried, &mut p2, &out2);
    assert_no_problems(p2);
}

#[test]
fn a_changed_spec_id_changes_every_requirement() {
    let spec = Spec::std();
    let ch = done(&spec);
    let mut renamed = spec.clone();
    renamed.id = "chg-renamed".into();
    let out = reratify(&ch, &renamed);
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    expect(&m, "R1", Class::Changed, &mut p, &out);
    expect(&m, "R2", Class::Changed, &mut p, &out);
    assert_no_problems(p);
}

#[test]
fn key_order_and_comments_outside_strings_do_not_change_a_requirement() {
    let spec = Spec::std();
    let ch = done(&spec);
    let mut edited = spec.clone().set_statement("R1", "firsT");
    edited.req_mut("R2").swap_keys = true;
    edited.tail = "\n# trailing comment\n".into();
    let out = reratify(&ch, &edited);
    let m = classify(&out, &IDS);
    let mut p = Vec::new();
    expect(&m, "R1", Class::Changed, &mut p, &out);
    expect(&m, "R2", Class::Carried, &mut p, &out);
    assert_no_problems(p);
}

#[test]
fn every_key_of_the_table_counts_canon_falsifiable_and_unknown_keys() {
    let mut p = Vec::new();
    for (label, v1, v2) in [
        (
            "falsifiable flipped",
            "falsifiable = true",
            "falsifiable = false",
        ),
        (
            "canon edited",
            "canon = [\"a.rs:1\"]",
            "canon = [\"a.rs:2\"]",
        ),
        ("unknown key edited", "note = \"x\"", "note = \"y\""),
    ] {
        let mut spec = Spec::std();
        spec.req_mut("R2").extra = vec![v1.into()];
        let ch = done(&spec);
        let mut edited = spec.clone();
        edited.req_mut("R2").extra = vec![v2.into()];
        let out = reratify(&ch, &edited);
        let m = classify(&out, &IDS);
        expect(&m, "R2", Class::Changed, &mut p, &format!("{label}: {out}"));
        expect(&m, "R1", Class::Carried, &mut p, &format!("{label}: {out}"));
    }
    // A key added to R2 changes it as well.
    let spec = Spec::std();
    let ch = done(&spec);
    let mut edited = spec.clone();
    edited.req_mut("R2").extra = vec!["falsifiable = true".into()];
    let out = reratify(&ch, &edited);
    expect(&classify(&out, &IDS), "R2", Class::Changed, &mut p, &out);
    assert_no_problems(p);
}
