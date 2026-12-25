// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog c710d6d1: after a re-ratification (A3) that carries an unchanged
//! requirement's RED into the new evidence epoch, `fde report` exits 0 but
//! `fde intake done` refuses with "no RED witness".
//!
//! Contract: whatever `report` accepts as RED, `intake done` accepts as a RED
//! witness.

mod common;
mod stage3_p8_support;

use std::fs;

use common::{code, git, show, stderr, stdout};
use stage3_p8_support::{run, typed_engagement, Stub, TASK};

#[test]
#[ignore = "backlog c710d6d1: RED until fixed"]
fn intake_done_accepts_the_carried_red_that_report_accepts() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    s.with_empty_tags();
    let intake = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(code(&intake), Some(0), "fixture intake: {}", show(&intake));
    e.ratify();

    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "fixture RED: {}", show(&red));
    let red_head = git(e.root(), &["rev-parse", "HEAD"]).trim().to_owned();
    fs::write(&flag, "").unwrap();

    // Add a regression guard and re-ratify: R1 is unchanged, so its RED is
    // carried into the new epoch; the guard G1 completes on a PASS, so the new
    // epoch holds no RED record of its own.
    let spec = fs::read_to_string(&e.spec).unwrap();
    let edited = format!(
        "{spec}\n[[requirement]]\nid = \"G1\"\nstatement = \"guard\"\n\
         acceptance = [\"observable for G1\"]\nkind = \"guard\"\n"
    );
    fs::write(&e.spec, edited).unwrap();
    e.ratify();

    let green = e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&green), Some(0), "fixture GREEN: {}", show(&green));
    let pass = e.fde(&["evidence", "pass", "--req", "G1", "--cmd", "true"]);
    assert_eq!(code(&pass), Some(0), "fixture PASS: {}", show(&pass));
    let report = e.fde(&["report"]);
    assert_eq!(code(&report), Some(0), "fixture report: {}", show(&report));
    assert!(
        stdout(&report).contains("carried over"),
        "fixture: the RED must be a carried one: {}",
        show(&report)
    );

    let done = run(&s, true, e.root(), &e.state.path, &["intake", "done"]);
    assert!(
        !stderr(&done).contains("no RED witness"),
        "report is 0 but intake done sees no RED witness: {}",
        show(&done)
    );
    assert_eq!(code(&done), Some(0), "intake done: {}", show(&done));
    let dones = s.calls_of("done");
    assert_eq!(dones.len(), 1, "backlog done once: {:?}", s.calls());
    let argv = &dones[0];
    let after = |flag: &str| {
        let i = argv.iter().position(|a| a == flag);
        i.and_then(|i| argv.get(i + 1)).map(String::as_str)
    };
    assert_eq!(after("--test"), Some(cmd.as_str()), "{argv:?}");
    assert_eq!(after("--red-rev"), Some(red_head.as_str()), "{argv:?}");
}
