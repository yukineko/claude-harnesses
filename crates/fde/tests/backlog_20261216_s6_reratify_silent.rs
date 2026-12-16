// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog S6: a re-ratification that changes no requirement fingerprint (spec bytes
//! change, e.g. a comment is added) drops every record of the earlier epoch ("ignored: N
//! record(s) from an earlier ratification"), yet `fde ratify --by-ask` succeeds
//! silently. Expected after the fix: stdout classifies each requirement
//! (changed / unchanged / dropped) and, when every record is dropped, a line
//! starting `fde: warning:` states the count and the reason. The carry rule
//! itself (only failures are carried) is not changed.
//! Run: `cargo test -p fde --test backlog_20261216_s6_reratify_silent -- --ignored`.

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
#[ignore = "RED(backlog:S6): a re-ratify that drops all evidence prints no `fde: warning:` line"]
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
#[ignore = "RED(backlog:S6): a successful re-ratify prints no per-requirement classification"]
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
