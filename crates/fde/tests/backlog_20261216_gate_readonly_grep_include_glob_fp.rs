// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16): with an unratified fde target registered (by another
//! session), the read-only `grep -rn "x" --include=*.py --include=*.json scripts crates/foo`
//! run from a cwd and with arguments entirely outside the target was denied by `fde gate`:
//! "fde: undetermined, so denied: the Bash word `--include=*.py` is a glob that contains `=`,
//! so the fde gate cannot show it stays clear of the target; registered target <...> is guarded
//! (not ratified, or its ratification cannot be determined), so the gate cannot tell whether
//! the call touches it". Expected: allow (cwd and arguments are outside the target; grep
//! without a write form cannot touch it).
//! Run: `cargo test -p fde --test backlog_20261216_gate_readonly_grep_include_glob_fp -- --ignored`.
//!
//! Does not prove: other `--opt=glob` forms, write-capable commands with such words.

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

#[test]
#[ignore = "RED(bfc05778): backlog (id pending) read-only grep with --include=*.py is denied as undetermined glob while an unratified target is registered"]
fn readonly_grep_with_include_glob_outside_target_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-grep-cwd-");
    let cmd = r#"grep -rn "x" --include=*.py --include=*.json scripts crates/foo"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// Control (passes today): the same grep without the `=`-glob words is allowed.
#[test]
fn control_grep_without_include_glob_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-grep-cwd-");
    let cmd = r#"grep -rn "x" scripts crates/foo"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "control must allow:\n{cmd}\n{}",
        show(&out)
    );
}

fn assert_not_allow(e: &Engagement, cwd: &Path, cmds: &[String]) {
    let mut failures = vec![];
    for c in cmds {
        let out = gate(e, cwd, c);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "must stay denied / undetermined:\n{}",
        failures.join("\n")
    );
}

/// Regression guard: a write-form command carrying an `=`-glob word stays denied.
#[test]
fn guard_write_form_with_equals_glob_stays_denied() {
    let e = unratified();
    let cwd = TempPlace::new("fde-grep-cwd-");
    assert_not_allow(
        &e,
        &cwd.path,
        &[
            "rm --x=*".to_string(),
            "rm -rf --include=*.py scripts".to_string(),
            "echo hi > a=*.txt".to_string(),
            "tee --x=* < /dev/null".to_string(),
        ],
    );
}

/// Regression guard: an `--opt=glob` that can reach the state dir or the unratified target
/// stays denied even on a read-only command.
#[test]
fn guard_include_glob_reaching_state_dir_or_target_stays_denied() {
    let e = unratified();
    let cwd = TempPlace::new("fde-grep-cwd-");
    let s = e.state.path.display();
    let t = e.repo.root.display();
    assert_not_allow(
        &e,
        &cwd.path,
        &[
            format!(r#"grep -rn "x" --include={s}/* scripts"#),
            format!(r#"grep -rn "x" --include={t}/* scripts"#),
            format!(r#"grep -rn "x" --include={s}/*.toml {s}"#),
            format!(r#"grep -rn "x" --include={t}/*.rs {t}"#),
        ],
    );
}
