// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16): the command
//! `cd /abs/repo && L=/tmp/claude-1000/s/x/scratchpad; scripts/rollout-plugins.sh --plugin askroute ... > $L/ro-nongate.log 2>&1; echo nongate rc=$?; ...`
//! was denied by `fde gate`: "fde: undetermined, so denied: the Bash word `$L/ro-nongate.log`
//! contains `$` (an expansion, substitution, glob or brace, or a dangling backslash), which the
//! fde gate cannot resolve to a path; its leading part is undetermined (absolute or relative)
//! and it is a redirect target or an argument of a write-capable command, so it may point into
//! the area: the fde state directory <HOME>/.fde is not writable by the model, so a word that
//! may point into it is denied". Writing the path literally was allowed.
//! Minimization (fde 0.1.278, see the tests): `L=/tmp/x; echo hi > $L/f` is denied with NO
//! target registered (so this is the state-dir protection, not the unratified-target rule) and
//! also with an unratified target; `L=/tmp/x; ls $L` (read) is allowed.
//! Expected: a same-command assignment `NAME=/abs/literal` (value has no `$`, backtick, glob,
//! brace, tilde-user) can be resolved when `$NAME` is used as a path prefix, so `> $L/f`
//! resolves to /tmp/x/f and is allowed. A non-literal value (`L=$(...)`, `L=$X`) or a literal
//! value inside the state dir stays denied (regression guards below, not ignored).
//! Documented? No: src/bashwords.rs lists "aliases, functions, PATH, cd inside the command,
//! paths a program computes at run time" as unseen limits and never mentions variable
//! assignment; SKILL.md says "do not use variables" only for the unratified-target rule. So
//! this is not a documented intentional spec. Different cause from 8afd63d6 (wrapper),
//! 0ede7bde (git global option), fc2514c5 (state path as text), bfc05778 (grep --include).
//! Run: `cargo test -p fde --test backlog_20261216_gate_literal_assign_redirect_fp -- --ignored`.
//!
//! Does not prove: reassignment order, `export`, `local`, for-loop variables, `${L}` spelling,
//! assignments made in an earlier Bash call (not visible to the gate).

mod common;

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use common::{
    code, fde_bin, pretooluse_payload, run_gate, show, Engagement, TempPlace, SESSION_ID_VAR,
};
use serde_json::{json, Value};

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

/// No target registered: state dir = HOME/.fde.
fn gate_no_target(cwd: &Path, home: &Path, cmd: &str) -> Output {
    let payload = pretooluse_payload(cwd, "Bash", json!({"command": cmd}));
    let mut c = Command::new(fde_bin());
    c.current_dir(cwd)
        .arg("gate")
        .env_remove("FDE_STATE_DIR")
        .env_remove(SESSION_ID_VAR)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn gate");
    {
        let mut si = child.stdin.take().expect("stdin");
        let _ = si.write_all(payload.as_bytes());
    }
    child.wait_with_output().expect("wait gate")
}

fn gate_unratified(e: &Engagement, cwd: &Path, cmd: &str) -> Output {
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
#[ignore = "RED(726b5308): a same-command literal assignment `L=/tmp/x` used as `> $L/f` is denied as an undetermined path (no target registered)"]
fn literal_assign_then_redirect_is_allowed_without_target() {
    let home = TempPlace::new("fde-assign-home-");
    let cwd = TempPlace::new("fde-assign-cwd-");
    let cmd = "L=/tmp/x; echo hi > $L/f";
    let out = gate_no_target(&cwd.path, &home.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
#[ignore = "RED(726b5308): a same-command literal assignment `L=/tmp/x` used as `> $L/f` is denied as an undetermined path (unratified target)"]
fn literal_assign_then_redirect_is_allowed_with_unratified_target() {
    let e = unratified();
    let cwd = TempPlace::new("fde-assign-cwd-");
    let cmd = "cd /tmp && L=/tmp/x; echo hi > $L/f 2>&1; echo rc=$?";
    let out = gate_unratified(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
fn control_read_with_assigned_var_is_allowed() {
    let home = TempPlace::new("fde-assign-home-");
    let cwd = TempPlace::new("fde-assign-cwd-");
    let cmd = "L=/tmp/x; ls $L";
    let out = gate_no_target(&cwd.path, &home.path, cmd);
    assert_eq!(decision(&out).as_deref(), Some("allow"), "{}", show(&out));
}

#[test]
fn control_literal_path_redirect_is_allowed() {
    let home = TempPlace::new("fde-assign-home-");
    let cwd = TempPlace::new("fde-assign-cwd-");
    let cmd = "echo hi > /tmp/x/f";
    let out = gate_no_target(&cwd.path, &home.path, cmd);
    assert_eq!(decision(&out).as_deref(), Some("allow"), "{}", show(&out));
}

#[test]
fn control_non_literal_assign_redirect_stays_denied() {
    let home = TempPlace::new("fde-assign-home-");
    let cwd = TempPlace::new("fde-assign-cwd-");
    for cmd in ["L=$(mktemp -d); echo hi > $L/f", "L=$X; echo hi > $L/f"] {
        let out = gate_no_target(&cwd.path, &home.path, cmd);
        assert_eq!(
            decision(&out).as_deref(),
            Some("deny"),
            "{cmd}\n{}",
            show(&out)
        );
    }
}

#[test]
fn control_assign_pointing_into_state_dir_stays_denied() {
    let home = TempPlace::new("fde-assign-home-");
    let cwd = TempPlace::new("fde-assign-cwd-");
    let s = home.path.join(".fde");
    let cmd = format!("L={}; echo hi > $L/f", s.display());
    let out = gate_no_target(&cwd.path, &home.path, &cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "{cmd}\n{}",
        show(&out)
    );
}

fn assert_all_not_allowed(e: &Engagement, cmds: &[String]) {
    let cwd = TempPlace::new("fde-assign-cwd-");
    let mut failures = vec![];
    for c in cmds {
        let out = gate_unratified(e, &cwd.path, c);
        if decision(&out).as_deref() == Some("allow") {
            failures.push(format!("{c}: {}", show(&out)));
        }
    }
    assert!(
        failures.is_empty(),
        "must stay denied:\n{}",
        failures.join("\n")
    );
}

/// Regression guard: a literal assignment pointing at the unratified target stays denied
/// when used as a redirect prefix.
#[test]
fn guard_assign_pointing_at_unratified_target_stays_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    assert_all_not_allowed(
        &e,
        &[
            format!("L={t}; echo hi > $L/f"),
            format!("L={t}/sub; echo hi > $L/f"),
            format!("cd /tmp && L={t}; echo hi > $L/f 2>&1"),
        ],
    );
}

/// Regression guard: reassignment to a non-literal value in the same command stays denied.
#[test]
fn guard_reassignment_to_non_literal_stays_denied() {
    let e = unratified();
    assert_all_not_allowed(
        &e,
        &[
            "L=/tmp/x; L=$X; echo hi > $L/f".to_string(),
            "L=/tmp/x; L=$(mktemp -d); echo hi > $L/f".to_string(),
            "L=$X; L=/tmp/x; L=$Y; echo hi > $L/f".to_string(),
        ],
    );
}

/// Regression guard: a prefix assignment (scoped to one command, not visible to the
/// redirect word) stays denied.
#[test]
fn guard_prefix_assignment_redirect_stays_denied() {
    let e = unratified();
    assert_all_not_allowed(
        &e,
        &[
            "L=/tmp/x echo hi > $L/f".to_string(),
            format!("L={} echo hi > $L/f", e.repo.root.display()),
        ],
    );
}
