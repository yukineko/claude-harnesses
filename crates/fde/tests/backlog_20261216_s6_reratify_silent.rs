// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog S6: a re-ratification that changes no requirement fingerprint (spec bytes
//! change, e.g. a comment is added) drops every record of the earlier epoch ("ignored: N
//! record(s) from an earlier ratification"), yet `fde ratify --by-ask` succeeds
//! silently. Expected after the fix: stdout classifies each requirement
//! (changed / unchanged / dropped) and, when every record is dropped, a line
//! starting `fde: warning:` states the count and the reason. The carry rule
//! itself (only failures are carried) is not changed.
//! Run: `cargo test -p fde --features test-grant-dir --test backlog_20261216_s6_reratify_silent`.

mod change_support;
mod common;
mod deliver_support;

use change_support::*;
use common::{code, show, stdout};

/// R1 and R2 done (RED + GREEN = 4 records), ratified; then only an assumption
/// is added and the spec is ratified again. Returns the re-ratify output.
fn reratify_with_added_assumption() -> (Ch, std::process::Output) {
    let spec = Spec::std();
    let ch = Ch::new(Mode::ByAsk, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let mut edited = spec.clone();
    edited.tail = "\n# a comment: no fingerprint changes\n".into();
    ch.set_spec(&edited);
    let out = ch.ratify();
    assert_eq!(
        code(&out),
        Some(0),
        "premise: re-ratify must succeed: {}",
        show(&out)
    );
    (ch, out)
}

#[test]
fn reratify_dropping_all_evidence_prints_a_warning_with_the_count() {
    let (_ch, out) = reratify_with_added_assumption();
    let so = stdout(&out);
    let warn = so.lines().find(|l| l.starts_with("fde: warning:"));
    assert!(
        warn.is_some(),
        "stdout must contain a line starting `fde: warning:` (all earlier-epoch evidence is dropped); stdout={so:?}"
    );
    let w = warn.unwrap();
    // 2 requirements x (RED + GREEN) = 4 records fall out of the epoch.
    assert!(
        w.contains('4'),
        "the warning must carry the count of dropped records (4): {w:?}"
    );
}

#[test]
fn reratify_prints_a_per_requirement_classification() {
    let (_ch, out) = reratify_with_added_assumption();
    let so = stdout(&out);
    let m = classify(&so, &["R1", "R2"]);
    assert!(
        m.contains_key("R1") && m.contains_key("R2"),
        "stdout must classify both R1 and R2 (changed/unchanged/dropped); classified={:?} stdout={so:?}",
        m.keys().collect::<Vec<_>>()
    );
}

// ---------------------------------------------------------------- R3 (mixed / modes)

/// R1,R2,R3 done under `mode` and ratified; then R1's statement is edited
/// (changed), R2 is untouched (unchanged, carried over) and R3 is removed
/// (dropped). Returns the re-ratify stdout.
fn mixed_reratify(mode: Mode) -> String {
    let spec = Spec::with(&[("R1", "one"), ("R2", "two"), ("R3", "three")]);
    let ch = Ch::new(mode, &spec);
    for id in ["R1", "R2", "R3"] {
        ch.done(id, &format!("{id}-a"));
    }
    ch.set_spec(&spec.clone().set_statement("R1", "oneX").remove("R3"));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
    stdout(&out)
}

fn assert_mixed_classified(mode: Mode) {
    let so = mixed_reratify(mode);
    let m = classify(&so, &["R1", "R2", "R3"]);
    let mut p = Vec::new();
    for (id, c) in [
        ("R1", Class::Changed),
        ("R2", Class::Carried),
        ("R3", Class::Removed),
    ] {
        if m.get(id) != Some(&c) {
            p.push(format!(
                "{id}: expected {c:?}, got {:?}; stdout={so:?}",
                m.get(id)
            ));
        }
    }
    assert_no_problems(p);
}

#[test]
fn mixed_reratify_classifies_each_requirement_by_ask() {
    assert_mixed_classified(Mode::ByAsk);
}

#[test]
fn mixed_reratify_classifies_each_requirement_delegated() {
    assert_mixed_classified(Mode::Delegated);
}

/// R1,R2 done under Delegated, then only a comment is added (no fingerprint changes).
fn delegated_comment_only_reratify() -> String {
    let spec = Spec::std();
    let ch = Ch::new(Mode::Delegated, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    let mut edited = spec.clone();
    edited.tail = "\n# a comment: no fingerprint changes\n".into();
    ch.set_spec(&edited);
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: {}", show(&out));
    stdout(&out)
}

#[test]
fn delegated_reratify_prints_a_per_requirement_classification() {
    let so = delegated_comment_only_reratify();
    let m = classify(&so, &["R1", "R2"]);
    assert!(
        m.contains_key("R1") && m.contains_key("R2"),
        "delegated stdout must classify R1 and R2; classified={:?} stdout={so:?}",
        m.keys().collect::<Vec<_>>()
    );
}

#[test]
fn delegated_dropping_all_evidence_prints_a_warning_with_the_count() {
    let so = delegated_comment_only_reratify();
    let w = so.lines().find(|l| l.starts_with("fde: warning:"));
    assert!(
        w.is_some(),
        "delegated: need a `fde: warning:` line; stdout={so:?}"
    );
    assert!(
        w.unwrap().contains('4'),
        "warning must carry count 4: {w:?}"
    );
}

/// Over-warning regression: when some evidence is carried over (R2), no
/// `fde: warning:` line may appear; classification lines only.
fn assert_no_warning_when_carried(mode: Mode) {
    let so = mixed_reratify(mode);
    assert!(
        !classify(&so, &["R1", "R2", "R3"]).is_empty(),
        "classification lines must be printed (guards a vacuous pass); stdout={so:?}"
    );
    assert!(
        !so.lines().any(|l| l.starts_with("fde: warning:")),
        "evidence is carried over (R2): no `fde: warning:` line allowed; stdout={so:?}"
    );
}

#[test]
fn partial_drop_prints_no_warning_by_ask() {
    assert_no_warning_when_carried(Mode::ByAsk);
}

#[test]
fn partial_drop_prints_no_warning_delegated() {
    assert_no_warning_when_carried(Mode::Delegated);
}
