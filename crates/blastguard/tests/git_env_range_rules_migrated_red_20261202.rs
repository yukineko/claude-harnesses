#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (git-env-range-migrate, C2 GitEnvRange, 2026-12-02): the range-Deny of
//! the git environment / git config (`src/detect/readings/git_env_range.rs`)
//! must be decided by declarative rules / facts through the rule engine, not by
//! the hand-written `Decision::deny(..)` sites of that module.
//!
//! Rule ids the implementer must define in `rules/git_env_range.toml`
//! (`Family::GitEnvRange`, added to `MIGRATED_FAMILIES`); every id must start
//! with `git_env_range.`:
//!   - `git_env_range.nonstatic_value`   GIT_WORK_TREE / GIT_DIR / ... assigned a value the text does not fix
//!   - `git_env_range.config_inject`     GIT_CONFIG_COUNT / _KEY_n / _VALUE_n assigned (any value)
//!   - `git_env_range.read_assigned`     such a name assigned by `read` / `printf -v`
//!   - `git_env_range.unreadable_source` `. FILE` where FILE exists but cannot be read
//!   - `git_env_range.config_write`      `git config core.worktree ..` followed by a later git
//! Which input maps to which id is NOT asserted (only: an id defined in some
//! `rules/*.toml` with the `git_env_range.` prefix is attributed). The
//! static-path probe (`NAME=<static path> git rm ..` recursing into the whole
//! judge) is deliberately not tied to an id here.
//!
//! PARITY ORACLE (existing tests, NOT duplicated; they keep asserting the
//! verdicts): `tests/rework_5ab1661f_20261130.rs` (lines 124-140 hold the rows
//! reused here), `tests/verifier_5c848034_r1_20261129.rs` / `_r2_` / `_r3_`,
//! `tests/verifier_badf720d_r1_20261129.rs` / `_r2_`,
//! `tests/env_exec_vars_followup_675eb991.rs`,
//! `tests/reversible_probe_inherited_git_dir.rs`, `tests/cd_and_chain_equivalence.rs`.
//! This file only asserts WHO decides.
//!
//! DOES NOT PROVE: reason text; the static-path probe; depth handling of
//! nested `. file` sources; the 64 KiB source cap; Ask->Deny hardening of the
//! probe; that the rule ids map one-to-one to the inputs.

use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn all_rules_text() -> String {
    let dir = crate_path("rules");
    let mut text = String::new();
    let mut n = 0;
    for ent in fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}")) {
        let p = ent.unwrap_or_else(|e| panic!("entry: {e}")).path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            text.push_str(&fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p:?}: {e}")));
            text.push('\n');
            n += 1;
        }
    }
    assert!(n >= 5, "only {n} rules/*.toml found");
    text
}

fn defines_id(toml: &str, id: &str) -> bool {
    toml.lines().any(|l| {
        l.trim()
            .strip_prefix("id")
            .map(|r| r.trim_start())
            .and_then(|r| r.strip_prefix('='))
            .map(|r| r.trim() == format!("\"{id}\""))
            .unwrap_or(false)
    })
}

/// Rows from `rework_5ab1661f_20261130.rs` lines 124 and 137-140, plus
/// `$x` rows of the same family (non-static value).
const DENY_ROWS: &[&str] = &[
    "GIT_WORK_TREE=$x git status",
    "export GIT_DIR=$x; git status",
    "GIT_CONFIG_SYSTEM=$x git status",
    "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=core.worktree GIT_CONFIG_VALUE_0=/etc git status",
    "export GIT_CONFIG_VALUE_0=/etc; git status",
    "printf -v GIT_CONFIG_KEY_0 %s core.worktree; git status",
    "git config core.worktree && git status",
];

/// With the legacy verdict faked to Allow the engine alone must refuse, with
/// an id defined in a `rules/*.toml`.
#[test]
#[ignore = "RED: engine says Allow for GIT_WORK_TREE=$x git status; no git_env_range.* rule"]
fn git_env_range_refused_by_engine_rule_with_id() {
    let toml = all_rules_text();
    for cmd in DENY_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)),
            "{cmd:?}: engine must Deny when legacy says Allow; final={fin:?}"
        );
        let id = diff
            .unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"))
            .rule_id
            .unwrap_or_else(|| panic!("{cmd:?}: decision not attributed to a rule id"));
        assert!(
            defines_id(&toml, &id) && id.starts_with("git_env_range."),
            "{cmd:?}: rule id {id:?} is not a git_env_range.* id defined in rules/*.toml"
        );
    }
}

/// `. FILE` where FILE exists but is unreadable (mode 000): undetermined ->
/// Deny, decided by the engine.
#[test]
#[ignore = "RED: engine says Allow for an unreadable sourced file; no git_env_range.* rule"]
fn unreadable_source_refused_by_engine_rule() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join("blastguard_c2_red_20261202");
    fs::create_dir_all(&dir).unwrap();
    let f = dir.join("unreadable.sh");
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).ok();
    fs::write(&f, "true\n").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(
        fs::read_to_string(&f).is_err(),
        "fixture is readable (running as root?) - cannot observe the Undetermined case"
    );
    let cmd = format!(". {}; git status", f.display());
    let (fin, diff) = compose_detect(&cmd, Decision::Allow, None);
    fs::set_permissions(&f, fs::Permissions::from_mode(0o600)).ok();
    assert!(matches!(fin, Decision::Deny(_)), "{cmd:?}: final={fin:?}");
    let id = diff.and_then(|d| d.rule_id).expect("no rule id");
    assert!(
        defines_id(&all_rules_text(), &id) && id.starts_with("git_env_range."),
        "id {id:?}"
    );
}

/// Controls that must stay Allow through the engine (`rework_5ab1661f_20261130.rs`
/// lines 125/131 and the Inert / NullOnly table rows).
#[test]
fn controls_stay_allow() {
    for cmd in [
        "git config --get core.worktree && git status",
        "echo 'GIT_WORK_TREE=$x'; git status",
        "GIT_CONFIG_NOSYSTEM=1 git status",
        "GIT_CONFIG_GLOBAL=/dev/null git status",
        "git status",
    ] {
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        assert!(matches!(fin, Decision::Allow), "{cmd:?}: final={fin:?}");
    }
}

/// `Family::GitEnvRange` is migrated.
#[test]
#[ignore = "RED: C2 GitEnvRange not migrated (Family::GitEnvRange absent from MIGRATED_FAMILIES)"]
fn family_is_in_migrated_families() {
    let src = fs::read_to_string(crate_path("src/ruleengine/mod.rs")).unwrap();
    let at = src
        .find("MIGRATED_FAMILIES")
        .and_then(|i| src[i..].find("= &[").map(|j| i + j))
        .expect("MIGRATED_FAMILIES definition not found");
    let end = src[at..].find("];").expect("end of array") + at;
    assert!(
        src[at..end].contains("Family::GitEnvRange"),
        "Family::GitEnvRange is not in MIGRATED_FAMILIES"
    );
}

/// The legacy module no longer constructs any Decision.
#[test]
#[ignore = "RED: git_env_range.rs still constructs Decision::deny"]
fn legacy_git_env_range_constructs_no_decision() {
    let src = fs::read_to_string(crate_path("src/detect/readings/git_env_range.rs")).unwrap();
    assert!(src.len() > 1000, "read empty/short");
    for pat in [
        "Decision::deny(",
        "Decision::ask(",
        "Decision::Deny(",
        "Decision::Ask(",
    ] {
        assert!(
            !src.contains(pat),
            "git_env_range.rs still constructs {pat}"
        );
    }
}
