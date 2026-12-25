// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16): with an unratified fde target registered, the command
//! `for p in fetchguard flow ship; do timeout 60 claude plugin uninstall $p@yukineko 2>&1 | tail -1; done; ...`
//! was denied by `fde gate`: "fde: undetermined, so denied: the Bash word `$p@yukineko` contains
//! `$` (an expansion, substitution, glob or brace, or a dangling backslash), which the fde gate
//! cannot resolve to a path; ... it is a redirect target or an argument of a write-capable
//! command, so it may point into the area: the fde state directory ... is not writable by the
//! model". The same text expanded to 3 lines without `$p` was allowed.
//! Minimization (observed 2026-12-16, behaviour of that time): NOT the for loop, NOT `claude`,
//! NOT `2>&1 | tail`. The decisive element was the `timeout 60` prefix: `claude plugin uninstall
//! $x@yukineko`, `ls $x`, `unknowncmd $x` were all allowed, but `timeout 60 ls $x` /
//! `timeout 60 claude plugin uninstall $x` were denied (an undefined `$x` behaves the same as a
//! loop variable).
//!
//! Since the d43b61ef reversal (unlisted command names are write-capable), only a listed
//! read-only command is allowed with such a word: `ls $x` and `echo ... $x@yukineko` are
//! allowed, while `claude plugin uninstall $x@yukineko` and `unknowncmd $x` are denied.
//!
//! Original cause: `segment_writes` (src/bashwords.rs) treated every WRAPPERS name (sudo/env/timeout/nohup/nice/...)
//! as write-capable without looking at the wrapped command. Different code path from 0ede7bde
//! (`git_writes` global options), fc2514c5 (state path as text) and bfc05778 (grep --include
//! glob), so a fix of those does not fix this. Expected: peel the wrapper and its own
//! options/operands and classify the wrapped command; an unpeelable wrapper stays write-capable.
//! Run: `cargo test -p fde --test backlog_20261216_gate_wrapper_dollar_fp`.
//!
//! Does not prove: resolving a for-loop variable to its literal values (a possible refinement),
//! nor wrappers other than `timeout`.

mod common;

use std::path::Path;
use std::process::Output;

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempPlace};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn gate(e: &Engagement, cwd: &Path, cmd: &str) -> Output {
    let p = pretooluse_payload(
        cwd,
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    run_gate(cwd, &e.state.path, p.as_bytes())
}

fn unratified() -> Engagement {
    let e = Engagement::new(REQS);
    e.begin();
    assert_eq!(code(&e.fde(&["status"])), Some(1), "fixture: unratified");
    e
}

/// Proves: `timeout 60` in front of the read-only `ls` with a `$x` word is allowed.
/// Does not prove: the same for other wrappers or other read-only commands.
#[test]
fn timeout_wrapped_readonly_with_dollar_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    let cmd = r#"timeout 60 ls $x"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// Proves: the gate's current answer for the originally observed for-loop command (allow).
/// Does not prove: that the loop variable is resolved, nor any behaviour of `claude` itself.
#[test]
fn observed_for_loop_with_timeout_claude_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    let cmd = r#"for p in fetchguard flow ship; do timeout 60 claude plugin uninstall $p@yukineko 2>&1 | tail -1; done"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// Proves: the same commands written out without `$` are allowed (control).
/// Does not prove: anything about words that contain an expansion.
#[test]
fn control_expanded_lines_without_dollar_are_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    let cmd = "timeout 60 claude plugin uninstall fetchguard@yukineko 2>&1 | tail -1\ntimeout 60 claude plugin uninstall flow@yukineko 2>&1 | tail -1";
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// Proves: an unwrapped listed read-only command (`echo`) with a `$` word is allowed, so a
/// `$` alone does not cause a deny.
/// Does not prove: the same for other listed commands, nor for redirects with `$` targets.
#[test]
fn control_unwrapped_readonly_with_dollar_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    let cmd = r#"echo plugin uninstall $x@yukineko"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// Proves: an unlisted command name (`claude`) with a `$` word is denied while a target is
/// unratified (d43b61ef: unlisted names are write-capable).
/// Does not prove: that `claude plugin uninstall` actually writes anything, nor which rule or
/// reason produced the deny (only the decision is checked).
#[test]
fn unwrapped_unlisted_claude_with_dollar_is_denied() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    let cmd = r#"claude plugin uninstall $x@yukineko"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "must deny:\n{cmd}\n{}",
        show(&out)
    );
}

/// Regression guard: a wrapped write-capable command whose target is an unknown `$x` may
/// point into the state dir and must stay denied after any fix.
/// Proves: these three `rm` / `tee` forms are denied.
/// Does not prove: the same for other writers or other wrappers.
#[test]
fn guard_timeout_wrapped_writer_with_dollar_is_denied() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    for cmd in [r#"timeout 60 rm $x"#, r#"timeout 60 tee $x"#, r#"rm $x"#] {
        let out = gate(&e, &cwd.path, cmd);
        assert_eq!(
            decision(&out).as_deref(),
            Some("deny"),
            "must deny:\n{cmd}\n{}",
            show(&out)
        );
    }
}

/// Regression guard: an unknown wrapper in front of a `$` command, and a known wrapper whose
/// inner command is write-capable, stay denied.
/// Proves: `nice` wrapping `rm` / `tee` with a `$x` word is not allowed.
/// Does not prove: anything about an unknown wrapper name (no such case is asserted here), nor
/// that the decision is exactly `deny` (the check is "not allow").
#[test]
fn guard_unknown_wrapper_and_wrapped_writer_with_dollar_stay_denied() {
    let e = unratified();
    let cwd = TempPlace::new("fde-wrapdl-cwd-");
    let mut failures = vec![];
    // `wrapper-x rm $x` / `wrapper-x tee $x` are not pinned here: since the d43b61ef reversal
    // an unlisted program name is write-capable, so they are expected to be denied; that rule
    // is covered by backlog_d43b61ef_gate_unlisted_writers.
    for cmd in [r#"nice rm $x"#, r#"nice tee $x"#, r#"nice -n 5 rm $x"#] {
        let out = gate(&e, &cwd.path, cmd);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{cmd}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "must stay denied:\n{}",
        failures.join("\n")
    );
}
