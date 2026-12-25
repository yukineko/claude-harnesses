// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 5f8ae200: shell builtins are to be treated as naming no write path.
//! The gate only DECIDES here: nothing is executed.
//!
//! Proves:
//! - `export X=1 > <unratified target>/f` stays denied, both under a known cwd
//!   and after `cd $X` (absolute and relative redirect target), so treating
//!   builtin operands as non-writes must not drop the redirect (regression
//!   guards).
//! - `export PATH="$PWD/x:$PATH"` under a known cwd is allowed.
//!
//! Does not prove: other builtins (`pushd`, `set`, `local`, ...), other
//! redirect spellings (`>>`, `2>`, `&>`, `<>`), other expansions in an
//! `export` value, or that the hook cwd inside a target changes anything.

mod common;

use common::{pretooluse_payload, run_gate, stdout, Engagement};
use serde_json::{json, Value};

/// The gate's decision for `cmd` while an unratified target is registered. The
/// hook cwd is an empty directory outside the target (known to the gate).
fn decision(e: &Engagement, cmd: &str) -> Option<String> {
    let cwd = e.spec_dir.path.canonicalize().unwrap();
    let p = pretooluse_payload(&cwd, "Bash", json!({ "command": cmd }));
    let o = run_gate(&cwd, &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_str(stdout(&o).trim()).expect("gate prints JSON");
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .map(str::to_string)
}

fn assert_decision(e: &Engagement, cmd: &str, want: &str) {
    assert_eq!(decision(e, cmd).as_deref(), Some(want), "command: {cmd}");
}

/// An unratified engagement whose fixture is shown to deny the listed writer
/// `cp` into the target, so a verdict on another command is not vacuous.
fn engagement() -> (Engagement, String) {
    let e = Engagement::new(&[("R1", "the fix for R1")]);
    e.begin();
    let target = e.root().canonicalize().unwrap().display().to_string();
    assert_decision(&e, &format!("cp /dev/null {target}/f"), "deny");
    (e, target)
}

/// Regression guard. Proves: under a known cwd, `export` redirected into the
/// unratified target is denied, while the same redirect outside it is allowed.
/// Does not prove: other builtins or redirect operators.
#[test]
fn export_redirect_into_target_under_known_cwd_is_denied() {
    let (e, target) = engagement();
    let outside = e.spec_dir.path.canonicalize().unwrap();
    let control = format!("export X=1 > {}/f", outside.display());
    assert_decision(&e, &control, "allow");
    assert_decision(&e, &format!("export X=1 > {target}/f"), "deny");
}

/// Regression guard. Proves: after `cd $X`, `export` redirected to an absolute
/// path in the unratified target is denied. Does not prove: other builtins.
#[test]
fn export_redirect_into_target_under_unknown_cwd_is_denied() {
    let (e, target) = engagement();
    assert_decision(&e, &format!("cd $X && export X=1 > {target}/f"), "deny");
}

/// Regression guard. Proves: after `cd $X`, `export` redirected to a relative
/// path is denied, while the same `export` without a redirect is allowed. Does
/// not prove: other builtins.
#[test]
fn export_relative_redirect_under_unknown_cwd_is_denied() {
    let (e, _) = engagement();
    assert_decision(&e, "cd $X && export X=1", "allow");
    assert_decision(&e, "cd $X && export X=1 > f", "deny");
}

/// Proves: under a known cwd, prepending `$PWD/x` to `PATH` is allowed. Does not
/// prove: other variables or other expansions.
#[test]
fn export_path_pwd_under_known_cwd_is_allowed() {
    let (e, _) = engagement();
    assert_decision(&e, "export PATH=\"$PWD/x:$PATH\"", "allow");
}
