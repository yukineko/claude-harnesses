// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16): with an unratified fde target registered, the read-only
//! `for id in a b; do git -C /abs/repo grep -c "$id" HEAD -- .backlog/tasks.toml 2>/dev/null || echo 0; done`
//! was denied by `fde gate`: "fde: undetermined, so denied: the Bash word `\"$id\"` contains `$`
//! (an expansion, substitution, glob or brace, or a dangling backslash), which the fde gate
//! cannot resolve to a path; its leading part is undetermined (absolute or relative) and it is a
//! redirect target or an argument of a write-capable command, so it may point into the area:
//! the fde state directory ... is not writable by the model". Expected: allow (`$id` is a
//! search pattern of read-only `git grep`, not a path).
//! Minimization (observed): NOT the for loop, NOT the pattern `$`, NOT `2>/dev/null`: plain
//! `git grep -c "$id" HEAD -- f` and `git -C x grep -c pattern ...` are allowed; the decisive
//! element is a git global option (`-C <dir>` or `--no-pager`) before the subcommand combined
//! with a `$` word (also `git -C x log/show "$id"`). Different cause from bfc05778 (the
//! `--include=*.py` glob), so filed separately.
//! Run: `cargo test -p fde --test backlog_20261216_gate_git_global_opt_dollar_fp -- --ignored`.
//!
//! Does not prove: other git global options (`--git-dir`, `-c k=v`), non-git write-capable commands.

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
#[ignore = "RED(0ede7bde): read-only git with a global option (-C/--no-pager) and a `$` word is denied as undetermined path"]
fn git_C_grep_with_dollar_pattern_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-gitdl-cwd-");
    let cmd = r#"git -C /tmp/x grep -c "$id" HEAD -- .backlog/tasks.toml"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
#[ignore = "RED(0ede7bde): read-only git with a global option (-C/--no-pager) and a `$` word is denied as undetermined path"]
fn git_no_pager_grep_with_dollar_pattern_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-gitdl-cwd-");
    let cmd = r#"git --no-pager grep -c "$id" HEAD -- f"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
#[ignore = "RED(0ede7bde): read-only git with a global option (-C/--no-pager) and a `$` word is denied as undetermined path"]
fn observed_for_loop_command_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-gitdl-cwd-");
    let cmd = r#"for id in b0828560 bfc05778; do printf "%s main:" $id; git -C /home/hiroyuki_nakayama/src/harness grep -c "$id" HEAD -- .backlog/tasks.toml 2>/dev/null || echo 0; done"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
fn control_git_grep_dollar_without_global_opt_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-gitdl-cwd-");
    let cmd = r#"git grep -c "$id" HEAD -- .backlog/tasks.toml"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

#[test]
fn control_git_C_grep_without_dollar_is_allowed() {
    let e = unratified();
    let cwd = TempPlace::new("fde-gitdl-cwd-");
    let cmd = r#"git -C /tmp/x grep -c pattern HEAD -- .backlog/tasks.toml"#;
    let out = gate(&e, &cwd.path, cmd);
    assert_eq!(
        decision(&out).as_deref(),
        Some("allow"),
        "must allow:\n{cmd}\n{}",
        show(&out)
    );
}

/// Regression guard: a write-form git subcommand with a global option and a `$` word stays
/// denied.
#[test]
fn guard_git_global_opt_write_subcommand_with_dollar_stays_denied() {
    let e = unratified();
    let cwd = TempPlace::new("fde-gitdl-cwd-");
    let mut failures = vec![];
    for cmd in [
        r#"git -C /tmp/x commit $x"#,
        r#"git --no-pager push $x"#,
        r#"git -C /tmp/x push $x"#,
        r#"git --no-pager commit -m $x"#,
        r#"git -C /tmp/x checkout $x"#,
    ] {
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
