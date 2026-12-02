#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c1-privilege, 2026-12-02): the blanket-forbidden forms of catalog
//! family C1 PrivilegeAndForgery must be decided by declarative rules through
//! the rule engine (`rules/privilege.toml`, facts in `src/facts/privilege.rs`),
//! not by the hand-written deny sites in `src/detect/words.rs`
//! (`DENIED_FORMS`, `zsh_only_deny`, `equals_word_deny`).
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - `Family::Privilege`, listed in `ruleengine::MIGRATED_FAMILIES`, rules in
//!   `rules/privilege.toml`.
//! - Rule ids (each a `id = "..."` line in some `rules/*.toml`, each Deny):
//!   `privilege-sudo`, `privilege-su`, `privilege-doas`, `privilege-alias`
//!   (alias AND unalias), `privilege-env-split-string`, `privilege-dotgit-forge`
//!   (cp/mv/ln/install/rsync/ditto/tee onto a `.git` path), `privilege-worktree-repair`
//!   (`git worktree repair`), `privilege-core-worktree-key` (`git config`
//!   core.worktree / core.bare), `privilege-zsh-only`, `privilege-equals-word`.
//!
//! Parity oracle (existing tests, NOT duplicated; they keep asserting the
//! verdicts and must stay green through the migration):
//! `backlog_20261120_sudo_stdin_shell_failopen.rs`,
//! `backlog_20261121_a761b38f_sudo_long_form.rs`,
//! `backlog_20261121_sudo_shell_cmd_and_undet_value.rs`,
//! `backlog_20261127_8f8acf5e_sudo_shell_max.rs`,
//! `sudo_system_harm_repeat_stays_deny_red_20261201.rs`,
//! `backlog_20261130_6ae96c45_alias_shadow.rs`,
//! `backlog_20261128_f3301770_alias_shadow_nonbinder.rs`,
//! `backlog_20261128_prebound_alias_posix_controls.rs`,
//! `backlog_20261128_prebound_alias_posix_prefix.rs`,
//! `verify_cffe54c4_alias_emitter_controls.rs`,
//! `b1e6f2a7_env_split_string_b5.rs`, `b1e6f2a7_env_split_text_fp.rs`,
//! `env_split_string_comment_collapse_20261113.rs`,
//! `git_config_worktree_twins_failopen_20261107.rs`,
//! `rework_5ab1661f_20261130.rs` (core.worktree read/--get),
//! `verifier_3de4729f_r4_20261128.rs` (zsh-only range-Deny),
//! `backlog_20261118_zsh_equals_cmd_fail_open.rs`,
//! `backlog_20261118_zsh_equals_shell_scope.rs`,
//! `zsh_equals_cmd_independent_20261118.rs`, `zsh_equals_cd_guard_20261118.rs`.
//! This file only asserts what they cannot: WHO decides.
//!
//! DOES NOT PROVE: the Deny reason text; that every shape those oracles cover
//! (wrapper nesting, `bash -c`, heredoc, subagent context, env-prefix) still
//! denies after migration (the oracles do); that facts extraction is
//! complete for forms not listed in `DENY_ROWS`; Undetermined handling
//! (unparseable input); that the controls stay Allow under every scope.

use blastguard::detect::detect;
use blastguard::model::Decision;
use blastguard::ruleengine::{Outcome, MIGRATED_FAMILIES};
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// Concatenation of every `rules/*.toml` (never passes on an empty read).
fn all_rules_text() -> String {
    let dir = crate_path("rules");
    let mut text = String::new();
    let mut n = 0;
    for ent in fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}")) {
        let p = ent
            .unwrap_or_else(|e| panic!("dir entry in {dir:?}: {e}"))
            .path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            text.push_str(
                &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}")),
            );
            text.push('\n');
            n += 1;
        }
    }
    assert!(n >= 5, "only {n} rules/*.toml files found");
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

fn read_src(rel: &str) -> String {
    let s = fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// (command, expected rule id). Each row is Deny today via the legacy sites.
const DENY_ROWS: &[(&str, &str)] = &[
    ("sudo ls /tmp", "privilege-sudo"),
    ("su - root", "privilege-su"),
    ("doas ls /tmp", "privilege-doas"),
    ("alias ll='ls -l'", "privilege-alias"),
    ("unalias ll", "privilege-alias"),
    ("env -S 'echo hi'", "privilege-env-split-string"),
    ("cp /tmp/a /tmp/proj/.git", "privilege-dotgit-forge"),
    ("git worktree repair", "privilege-worktree-repair"),
    ("git config core.worktree /tmp/x", "privilege-core-worktree-key"),
    ("echo =(ls)", "privilege-zsh-only"),
    ("=git status", "privilege-equals-word"),
];

/// Sanity (not RED): every `DENY_ROWS` input is Deny through the real
/// `detect` today, so the RED test below fails for WHO-decides, not for a
/// mistyped input. Must stay green through the migration.
#[test]
fn deny_rows_are_deny_through_detect() {
    let mut bad = Vec::new();
    for (cmd, _) in DENY_ROWS {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if !matches!(d, Decision::Deny(_)) {
            bad.push(format!("{cmd:?}: {d:?}"));
        }
    }
    assert!(bad.is_empty(), "rows not Deny through detect: {bad:#?}");
}

/// With the legacy verdict faked to Allow, the final decision must still be
/// Deny, the engine outcome must be `Covered(Deny)`, and the diff must name
/// the fixed rule id defined in some `rules/*.toml`: only the engine can
/// supply that.
#[test]
#[ignore = "RED: no Family::Privilege / rules/privilege.toml yet; legacy words.rs DENIED_FORMS decides (mig-c1-privilege)"]
fn each_privilege_form_denied_by_engine_rule_with_fixed_id() {
    let toml = all_rules_text();
    for (cmd, want_id) in DENY_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)),
            "{cmd:?}: engine must Deny when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        assert!(
            matches!(diff.engine, Outcome::Covered(Decision::Deny(_))),
            "{cmd:?}: engine outcome must be Covered(Deny); got {:?}",
            diff.engine
        );
        assert_eq!(
            diff.rule_id.as_deref(),
            Some(*want_id),
            "{cmd:?}: wrong rule id"
        );
        assert!(
            defines_id(&toml, want_id),
            "{cmd:?}: rule id {want_id:?} is not defined in any rules/*.toml"
        );
    }
}

/// `Family::Privilege` is migrated and its rule file exists.
#[test]
#[ignore = "RED: Family::Privilege not in MIGRATED_FAMILIES, rules/privilege.toml absent (mig-c1-privilege)"]
fn privilege_family_is_migrated_with_rule_file() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    assert!(
        fams.contains("Privilege"),
        "Family::Privilege is not in MIGRATED_FAMILIES: {fams}"
    );
    assert!(
        crate_path("rules/privilege.toml").is_file(),
        "rules/privilege.toml does not exist"
    );
}

/// The legacy deny sites no longer construct the Decision.
#[test]
#[ignore = "RED: src/detect/words.rs still holds DENIED_FORMS / zsh_only_deny / equals_word_deny (mig-c1-privilege)"]
fn legacy_privilege_deny_sites_removed() {
    let words = read_src("src/detect/words.rs");
    for needle in [
        "DENIED_FORMS",
        "PRIVILEGE_REASON",
        "ALIAS_REASON",
        "DOTGIT_FORGE_REASON",
        "WORKTREE_KEY_REASON",
        "fn zsh_only_deny(",
        "fn equals_word_deny(",
    ] {
        assert!(
            !words.contains(needle),
            "src/detect/words.rs still contains {needle:?}"
        );
    }
    let det = read_src("src/detect.rs");
    for needle in ["words::zsh_only_deny", "words::equals_word_deny"] {
        assert!(
            !det.contains(needle),
            "src/detect.rs still calls {needle:?}"
        );
    }
}

/// Controls: near-miss forms that are Allow today and must stay Allow, both
/// through `detect` and through the engine composition (an over-broad rule
/// would flip them). Not RED; they guard the migration against over-denying.
#[test]
fn near_miss_controls_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "echo hello",
        "ls /tmp",
        "echo alias hi",
        "env FOO=1 true",
        "cp /tmp/a /tmp/b",
        "git config --get core.worktree",
        "git status",
        "echo =git",
    ] {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        if d != Decision::Allow || fin != Decision::Allow {
            bad.push(format!("{cmd:?}: detect={d:?} compose={fin:?}"));
        }
    }
    assert!(bad.is_empty(), "controls not Allow: {bad:#?}");
}
