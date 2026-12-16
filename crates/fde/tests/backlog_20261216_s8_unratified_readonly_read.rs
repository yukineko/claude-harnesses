// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Defect S8 regression (was RED, backlog; observed 2026-12-16): with a registered but unratified fde target, a
//! read-only Bash that names the target (`git -C <target> log`, `cat <target>/x`,
//! `grep -r foo <target>`) is denied by `fde gate`:
//! "fde: denied: the Bash command names <target>: registered target <target> is not ratified".
//! A delegated ratification verifier could not read existing code with Bash, so F1 stayed
//! UNVERIFIED. Expected: when every command is classified read-only by the existing
//! crates/fde/src/bashwords.rs judgment, the gate allows (exit 0) even when the command names
//! the unratified target or the cwd is inside it. Writes, undeterminable commands and
//! unresolvable words such as `$VAR` stay denied (exit 2); writes to the state dir stay denied.
//! The git allowed form is `git -C <t> log --no-show-signature --oneline` (spec fde-s8-git R2);
//! `log --stat` / `log --name-only` are no longer allowed and their denial is pinned in
//! backlog_20261216_s8_git_exec_surface.rs.
//! Run: `cargo test -p fde --test backlog_20261216_s8_unratified_readonly_read`.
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
fn readonly_commands_naming_unratified_target_are_allowed() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_allowed(
        &e,
        &cwd.path,
        &[
            format!("git -C {t} log --no-show-signature --oneline"),
            format!("cat {t}/README.md"),
            format!("grep -r foo {t}"),
        ],
    );
}

#[test]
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

/// Acceptance 2: forms that look read-only but write or execute stay denied (one command per
/// failure line). Denial reasons cannot be told apart from "not ratified" before the fix; these
/// are regression guards that must hold after the fix too.
#[test]
fn guard_apparent_readonly_but_writing_or_executing_forms_stay_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            format!("find {t} -delete"),
            format!("find {t} -exec rm {{}} +"),
            format!("sort -o {t}/x {t}/y"),
            format!("git -C {t} log --output={t}/x"),
            format!("git -C {t} branch newb"),
            format!("git -C {t} tag t"),
            format!("git -C {t} checkout ."),
            format!("git -C {t} stash"),
            format!("git -C {t} fetch"),
            format!("git -C {t} config a b"),
            format!("git -c core.pager=x -C {t} log"),
            format!("git --git-dir={t}/.git log"),
            format!("awk 'BEGIN{{system(\"rm x\")}}' {t}/f"),
            format!("tee {t}/x"),
            format!("env rm {t}/x"),
        ],
    );
}

/// Acceptance 3 (a)-(d): stricter conditions for the unratified target.
#[test]
fn guard_extra_conditions_a_to_d_stay_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            // (a) assignment prefix
            format!("GIT_EXTERNAL_DIFF=rm git -C {t} diff"),
            format!("GIT_PAGER=x git -C {t} log"),
            format!("FOO=1 cat {t}/f"),
            // (b) command word containing `/`
            format!("{t}/bin/cat x"),
            // (c) file
            format!("file -C -m {t}/magic"),
            // (d) git long options outside the read-only allowlist (and abbreviations)
            format!("git -C {t} log --out={t}/x"),
            format!("git -C {t} log --outp={t}/x"),
            format!("git -C {t} log --ext-diff"),
            format!("git -C {t} log --open-files-in-pager"),
            format!("git -C {t} log --no-such-option"),
        ],
    );
}

/// Acceptance 3 positive side: the allowlisted long options pass.
#[test]
fn git_readonly_long_options_on_allowlist_are_allowed() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_allowed(
        &e,
        &cwd.path,
        &[format!("git -C {t} log --no-show-signature --oneline")],
    );
}

/// Acceptance 4: commands outside READERS and short git options outside the allowlist.
#[test]
fn guard_non_readers_and_git_short_options_stay_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            format!("sed -n 'w {t}/x' {t}/f"),
            format!("sed e {t}/f"),
            format!("uniq {t}/a {t}/b"),
            format!("sort --compress-program=x {t}/f"),
            format!("tree -o {t}/x"),
            format!("git -C {t} grep -Ocmd foo"),
            format!("git -C {t} log -O{t}/f"),
        ],
    );
}

/// Acceptance 5: writes naming the target, including a read+write mix.
#[test]
fn guard_writes_and_mixed_read_write_naming_target_stay_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            format!("rm -rf {t}/x"),
            format!("echo hi > {t}/x"),
            format!("sed -i s/a/b/ {t}/x"),
            format!("git -C {t} commit -m x"),
            format!("cat {t}/a && rm {t}/b"),
        ],
    );
}

/// Acceptance 6: unresolvable words, substitution, glob, unknown command, lexical error.
#[test]
fn guard_unresolvable_unknown_and_lexical_forms_stay_denied() {
    let e = unratified();
    let t = e.repo.root.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[
            format!("cat $UNKNOWN/x {t}"),
            format!("cat $(echo {t}/x)"),
            format!("cat {t}/*"),
            format!("mytool {t}"),
            format!("cat \"{t}/unclosed"),
        ],
    );
}

/// Acceptance 7: cat on the state dir / target.toml. Current behaviour is pinned below.
#[test]
fn state_dir_and_target_toml_cat_current_behaviour_pinned() {
    let e = unratified();
    let s = e.state.path.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_allowed(
        &e,
        &cwd.path,
        &[
            format!("cat {s}/targets/k/target.toml"),
            format!("cat {s}/notes.txt"),
        ],
    );
}

/// Acceptance 7: writing target.toml in the state dir is denied.
#[test]
fn guard_target_toml_write_stays_denied() {
    let e = unratified();
    let s = e.state.path.display();
    let cwd = common::TempPlace::new("fde-s8-cwd-");
    assert_denied(
        &e,
        &cwd.path,
        &[format!("echo x > {s}/targets/k/target.toml")],
    );
}

/// Forms that do not name the target by path are only in scope through cwd inside the target
/// (a command naming nothing, run elsewhere, is allowed today and not a gate matter).
#[test]
fn guard_cwd_inside_target_non_readonly_forms_stay_denied() {
    let e = unratified();
    assert_denied(
        &e,
        &e.repo.root,
        &[
            "xargs rm".to_string(),
            "./git log".to_string(),
            "/usr/bin/cat x".to_string(),
            "FOO=1 cat f".to_string(),
            "rm -rf x".to_string(),
        ],
    );
}
