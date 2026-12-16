// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (defect S8, observed 2026-12-16): with a registered but unratified fde target, a
//! read-only Bash that names the target (`git -C <target> log`, `cat <target>/x`,
//! `grep -r foo <target>`) is denied by `fde gate`:
//! "fde: denied: the Bash command names <target>: registered target <target> is not ratified".
//! A delegated ratification verifier could not read existing code with Bash, so F1 stayed
//! UNVERIFIED. Expected: when every command is classified read-only by the existing
//! crates/fde/src/bashwords.rs judgment, the gate allows (exit 0) even when the command names
//! the unratified target or the cwd is inside it. Writes, undeterminable commands and
//! unresolvable words such as `$VAR` stay denied (exit 2); writes to the state dir stay denied.
//! Run: `cargo test -p fde --test backlog_20261216_s8_unratified_readonly_read -- --ignored`.
//!
//! Does not prove: other read-only commands, compound statements, pipes, Write/Edit tools,
//! ratified-target behavior, symlinked paths into the target.

mod common;

use std::path::Path;
use std::process::Output;

use common::{code, pretooluse_payload, run_gate, show, Engagement};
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

fn assert_allowed(e: &Engagement, cwd: &Path, cmds: &[String]) {
    let mut failures = vec![];
    for c in cmds {
        let out = gate(e, cwd, c);
        if decision(&out).as_deref() != Some("allow") || code(&out) != Some(0) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "read-only command naming the unratified target must allow (exit 0):\n{}",
        failures.join("\n")
    );
}

fn assert_denied(e: &Engagement, cwd: &Path, cmds: &[String]) {
    let mut failures = vec![];
    for c in cmds {
        let out = gate(e, cwd, c);
        if decision(&out).as_deref() == Some("allow") || code(&out) != Some(2) {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "must stay denied (exit 2):\n{}",
        failures.join("\n")
    );
}

#[test]
#[ignore = "RED(86d4c3ac): backlog 86d4c3ac"]
fn readonly_commands_naming_unratified_target_are_allowed() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_allowed(
        &e,
        &cwd.path,
        &[
            format!("git -C {t} log --oneline"),
            format!("cat {t}/README.md"),
            format!("grep -r foo {t}"),
        ],
    );
}

#[test]
#[ignore = "RED(86d4c3ac): backlog 86d4c3ac"]
fn readonly_grep_with_cwd_inside_unratified_target_is_allowed() {
    let e = unratified();
    assert_allowed(&e, &e.repo.root, &["grep -rn foo .".to_string()]);
}

/// Regression guard: writes / unresolvable words naming the target stay denied.
#[test]
fn guard_write_and_unresolvable_forms_naming_target_stay_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            format!("rm -rf {t}/x"),
            format!("echo hi > {t}/x"),
            format!("cat $UNKNOWN/x {t}"),
        ],
    );
}

/// Regression guard: writes to the state dir and target.toml stay denied.
#[test]
fn guard_state_dir_writes_stay_denied() {
    let e = unratified();
    let s = e.state.path.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            format!("echo hi > {s}/x"),
            format!("rm -rf {s}"),
            format!("echo hi > {s}/target.toml"),
        ],
    );
}
