#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R9 follow-up I5 (CLAUDE.md section 4: prose must match behaviour):
//! `fde remote-apply --help` claims fde "re-verifies via `backlog ask
//! verify-signed`", but fde verifies in-process through
//! `harness_core::remote_sig`. The help text must not make the false claim and
//! must say where verification really happens.
//!
//! Written by an independent test author, not the implementer.

use std::process::Command;

fn help() -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["remote-apply", "--help"])
        .output()
        .unwrap();
    assert!(out.status.success(), "help must exit 0");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn help_does_not_claim_reverification_through_backlog() {
    let h = help();
    assert!(
        !h.contains("verify-signed"),
        "help still says fde re-verifies through `backlog ask verify-signed`: {h}"
    );
}

#[test]
fn help_states_in_process_verification() {
    let h = help();
    assert!(
        h.contains("in-process") || h.contains("remote_sig"),
        "help must say verification is in-process (harness_core::remote_sig): {h}"
    );
}
