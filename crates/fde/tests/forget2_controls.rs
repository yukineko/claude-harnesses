// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-forget2: the routes that exist today keep their verdicts.
//! Run: `cargo test -p fde --test forget2_controls`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! (a), (b), (c) pass on 0.1.106 (they are the rule that must not move).
//! (d) and (e) start from the delivered fixture (R7/R10: was "accepted") and first assert the plain
//! `fde forget` is allowed, so they are RED on 0.1.106 and green only when R1
//! lands; after that only the FORM (d) or the effect (e) is observed.

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;

use common::{code, git, run_fde, show, stderr, Engagement, TempRepo};
use deliver_support::*;
use forget2_support::*;

// (a) zero evidence, same project: the gate allows and the binary removes
#[test]
fn a_zero_evidence_ratified_registration_is_forgotten_from_the_registering_project() {
    let fx = Fx::delegated(&std_spec());
    assert_allowed(
        &bash(&fx, &fx.root, "fde forget"),
        "zero evidence, ratified",
    );
    let out = fx.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
    assert!(!registration_exists(&fx));
}

#[test]
fn a_zero_evidence_unratified_registration_is_forgotten_from_the_registering_project() {
    let e = Engagement::new(&[("R1", "x")]);
    e.begin();
    let payload = common::pretooluse_payload(
        e.root(),
        "Bash",
        serde_json::json!({"command": "fde forget"}),
    );
    let out = common::run_gate(e.root(), &e.state.path, payload.as_bytes());
    assert_eq!(code(&out), Some(0), "gate: {}", show(&out));
    let out = e.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
}

// (b) evidence present, not delivered, another project: denied
#[test]
fn b_evidence_not_delivered_from_another_project_is_denied() {
    let fx = pending();
    let p = TempRepo::new();
    let cmd = format!("fde forget {}", fx.root.display());
    assert_denied(&bash(&fx, &p.root, &cmd), "another project");
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "not delivered, same project",
    );
}

// (c) `--by-ask`: gate always allows; removes only on a recorded approval
#[test]
fn c_by_ask_is_allowed_always_and_removes_only_with_an_approval() {
    let fx = done();
    let p = TempRepo::new();
    for (cwd, cmd) in [
        (fx.root.clone(), "fde forget --by-ask".to_string()),
        (
            p.root.clone(),
            format!("fde forget --by-ask {}", fx.root.display()),
        ),
    ] {
        assert_allowed(&bash(&fx, &cwd, &cmd), "by-ask is always allowed");
    }
    // Without an approval: exit 1 and nothing removed.
    let before = target_snapshot(&fx);
    let out = run_fde(&fx.root, &fx.state, &["forget", "--by-ask"]);
    assert_eq!(code(&out), Some(1), "no approval: {}", show(&out));
    assert_eq!(before, target_snapshot(&fx), "nothing removed");
    // With the approval: removed.
    ask_route_removes(&fx, &fx.root, None);
}

// (d) the FORM decides: chained, redirected, substituted, multi-argument
#[test]
fn d_only_the_exact_form_is_allowed_even_when_delivered() {
    let fx = done();
    assert_allowed(
        &bash(&fx, &fx.root, "fde forget"),
        "premise: delivered allows the plain form",
    );
    for cmd in [
        "fde forget; true",
        "fde forget && ls",
        "fde forget | cat",
        "fde forget > f",
        "fde forget x y",
        "fde forget $(echo x)",
        "echo hi; fde forget",
    ] {
        assert_denied_plain(&bash(&fx, &fx.root, cmd), cmd);
    }
}

// (e) the allowed forget touches nothing in the target repo
#[test]
fn e_allowed_forget_leaves_the_target_repo_and_target_toml_untouched() {
    let fx = done();
    assert_allowed(
        &bash(&fx, &fx.root, "fde forget"),
        "premise: delivered allows the plain form",
    );
    let tracked = git(&fx.root, &["ls-files"]);
    let read_all = || -> Vec<(String, Vec<u8>)> {
        tracked
            .lines()
            .map(|f| (f.to_string(), fs::read(fx.root.join(f)).unwrap()))
            .collect()
    };
    let status_before = git(&fx.root, &["status", "--porcelain"]);
    let files_before = read_all();
    let toml_before = fs::read(fx.target_dir().join("target.toml")).unwrap();
    let out = fx.fde(&["forget"]);
    assert_eq!(code(&out), Some(0), "forget: {}", show(&out));
    assert_eq!(status_before, git(&fx.root, &["status", "--porcelain"]));
    assert_eq!(files_before, read_all(), "tracked files byte-identical");
    assert_eq!(
        toml_before,
        fs::read(fx.target_dir().join("target.toml")).unwrap(),
        "target.toml byte-identical"
    );
    assert!(stderr(&out).contains("target.toml"));
}
