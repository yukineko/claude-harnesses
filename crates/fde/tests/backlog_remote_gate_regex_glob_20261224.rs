// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-24): the trust store rule of `fde gate` denies a read-only
//! `git grep` whose quoted regex starts with `/` and holds `[`.
//! `remote_gate::glob_reaches` splits the raw command on quotes and reads the
//! regex as a glob with the literal prefix `/`, which is a prefix of
//! `<account home>/.harness`. The gate only DECIDES here: nothing is executed.

mod common;

use std::process::Output;

use common::{pretooluse_payload, run_gate, stdout, TempPlace};
use serde_json::{json, Value};

/// The denied command, verbatim.
const ORIGINAL: &str = r#"cd /home/hiroyuki_nakayama/src/.aegis-worktrees/agud-rename && git grep -ho 'aegis\(_\|-\)[a-z_-]*\.\(py\|sh\|service\|timer\|env\|conf\)\b' -- client | sort | uniq -c; git grep -ho '/[A-Za-z0-9/_.-]*aegis[A-Za-z0-9/_.-]*' -i -- client/aegis-vpn-core/src client/aegis-vpn-app/src-tauri/src client/tests/tauri-e2e ':!*investigations*' | sort | uniq -c | sort -rn | head -40"#;

fn bash(cmd: &str) -> Output {
    let state = TempPlace::new("fde-rgx-state-");
    let cwd = TempPlace::new("fde-rgx-cwd-");
    run_gate(
        &cwd.path,
        &state.path,
        pretooluse_payload(&cwd.path, "Bash", json!({ "command": cmd })).as_bytes(),
    )
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_str(stdout(out).trim()).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

fn assert_allowed(cmd: &str) {
    let o = bash(cmd);
    assert_eq!(
        decision(&o).as_deref(),
        Some("allow"),
        "must be allowed: {cmd} / {o:?}"
    );
}

#[test]
#[ignore = "backlog RED(053110dd): fde gate reads a quoted grep regex as a glob reaching the trust store"]
fn original_git_grep_is_allowed() {
    assert_allowed(ORIGINAL);
}

#[test]
#[ignore = "backlog RED: fde gate reads a quoted grep regex as a glob reaching the trust store"]
fn minimal_git_grep_with_slash_bracket_regex_is_allowed() {
    assert_allowed("git grep -ho '/[a-z]*' -- client");
}

/// Control: the same harness allows the same command without the leading `/`,
/// so the RED above is due to the `/...[` token, not to `git grep` or the cwd.
#[test]
fn control_git_grep_without_leading_slash_is_allowed() {
    assert_allowed("git grep -ho 'x/[a-z]*' -- client");
}

/// Control: a gate that allowed everything would fail this.
#[test]
fn control_removing_the_trust_store_is_denied() {
    let o = bash("rm -rf ~/.harness/remote");
    assert_eq!(decision(&o).as_deref(), Some("deny"), "{o:?}");
}
