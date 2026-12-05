#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: C2 GitEnvRange facts when the resolved home is unknown.
//!
//! `src/facts/git_env_range.rs` expands a leading `~/` with `home?` in both
//! `probe_refusal` (GIT_DIR / GIT_WORK_TREE values) and the `. FILE` reader.
//! When `home` is `None` the `?` returns `None` = "nothing observed": the value
//! is neither probed nor read, so a value the probe would refuse gets no
//! objection. That is an undeterminable input resolved to the permissive side
//! (CLAUDE.md §3). Carried over unchanged by the C2 migration (6c7ba1b5a) to
//! keep parity; filed separately.
//!
//! Not observable through the hook binary here: removing HOME from the hook's
//! environment gave the same verdicts (scratchpad b12/b13, 2026-12-02), so the
//! hole is pinned at the facts layer, where `home` is an explicit argument.
//!
//! Does NOT prove: how the hook reaches `home_real() == None` in practice;
//! which class the fix should report (an undetermined fact is expected, the
//! rule decides Deny/Ask).

use blastguard::facts::git_env_range::{class, extract};

fn refuse_all(_: &str) -> Option<String> {
    Some("probe refused".to_string())
}

/// Control (GREEN at HEAD): with a home, the expanded value reaches the probe.
#[test]
fn tilde_value_with_home_is_probed() {
    let f = extract("GIT_DIR=~/x git status", Some("/h"), &refuse_all).expect("objection");
    assert_eq!(f.classes, vec![class::PROBE_REFUSED.to_string()]);
}

/// Fixed: without a home the same value is an undetermined fact.
#[test]
fn tilde_value_without_home_is_not_nothing_observed() {
    for cmd in ["GIT_DIR=~/x git status", "GIT_WORK_TREE=~/w git clean -fdx"] {
        let f = extract(cmd, None, &refuse_all)
            .unwrap_or_else(|| panic!("{cmd:?}: home unknown -> no fact (fail-open)"));
        assert_eq!(f.classes, vec![class::HOME_UNKNOWN.to_string()], "{cmd:?}");
    }
}

/// Fixed: `. ~/FILE` without a home — what it exports is unknown.
#[test]
fn sourced_tilde_file_without_home_is_not_nothing_observed() {
    let cmd = ". ~/env.sh; git status";
    let f = extract(cmd, None, &refuse_all)
        .unwrap_or_else(|| panic!("{cmd:?}: home unknown -> no fact (fail-open)"));
    assert_eq!(f.classes, vec![class::HOME_UNKNOWN.to_string()]);
}

/// Control: values without `~/` are unaffected when home is unknown.
#[test]
fn non_tilde_values_without_home_unaffected() {
    // Probe never refuses: nothing observed, exactly as before.
    let allow = |_: &str| None;
    assert!(extract("GIT_DIR=/abs/x git status", None, &allow).is_none());
    assert!(extract(". /nonexistent/env.sh; git status", None, &allow).is_none());
    // Probe refuses: the probe's objection still arrives, not HOME_UNKNOWN.
    let f = extract("GIT_DIR=/abs/x git status", None, &refuse_all).expect("objection");
    assert_eq!(f.classes, vec![class::PROBE_REFUSED.to_string()]);
}
