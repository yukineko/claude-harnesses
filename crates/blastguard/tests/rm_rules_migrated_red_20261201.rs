#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (rm-migrate, 2026-12-01): the per-command classification of `rm`
//! (flags/targets -> decision) must be decided by `rules/rm.toml` through the
//! declarative rule engine, not by the legacy `src/detect/rm.rs::analyze_rm`.
//! Path classification (system paths, protected, scratch places) may stay in
//! facts code in this first stage.
//!
//! Parity oracle (existing tests, NOT duplicated here): `rm_by_target.rs`,
//! `rm_unresolved_operand_ask_20261107.rs`, `worktree_root_rm.rs`,
//! `tmp_root_rm_wildcard_20261104.rs`, `home_asset_unlink_rmdir_and_opt_root.rs`,
//! `backlog_20261118_compound_line_weakens_sysdir_rm_deny.rs`,
//! `backlog_20261119_prefix_substitution_rm_system_harm.rs`,
//! `backlog_20261113_b2_subagent_rm_scratchpad.rs`, `backlog_ssh_private_key_rm.rs`,
//! `system_harm_bypass_round2_20261107.rs`, `system_harm_bypass_round2b_20261107.rs`,
//! `verify_987e3708_piped_relative_rm_controls.rs`. Those keep asserting the
//! verdicts; this file only asserts what they cannot: WHO decides.

use blastguard::model::Decision;
use blastguard::ruleengine::MIGRATED_FAMILIES;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// 1. The engine has an rm family and it is migrated.
#[test]
fn rm_family_is_in_migrated_families() {
    let names: Vec<String> = MIGRATED_FAMILIES.iter().map(|f| format!("{f:?}")).collect();
    assert!(
        names.iter().any(|n| n == "Rm"),
        "MIGRATED_FAMILIES must contain Family::Rm; got {names:?}"
    );
}

/// `rules/rm.toml` exists, is non-empty and declares a deny rule for tool = "rm".
#[test]
fn rules_rm_toml_exists_with_deny_rule() {
    let p = crate_path("rules/rm.toml");
    let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(!text.trim().is_empty(), "{p:?} is empty");
    assert!(
        text.contains("tool = \"rm\""),
        "no rule matches tool = \"rm\""
    );
    assert!(
        text.contains("decision = \"deny\""),
        "no deny rule in rules/rm.toml"
    );
}

/// 2. Rows taken from existing tests (`rm -rf /etc`: ask_learning_contract.rs
///    HARM_CMD; `rm -rf /usr/lib`: backlog_20261113_b2_subagent_rm_scratchpad.rs).
///    With legacy faked to Allow, the final decision must be Deny and the diff must
///    name a rule id defined in rules/rm.toml: only the engine can supply that.
const DENY_ROWS: &[&str] = &["rm -rf /etc", "rm -rf /usr/lib"];

#[test]
fn system_target_rm_denied_by_engine_rule_with_id() {
    let toml = fs::read_to_string(crate_path("rules/rm.toml"))
        .unwrap_or_else(|e| panic!("cannot read rules/rm.toml: {e}"));
    assert!(!toml.trim().is_empty(), "rules/rm.toml is empty");
    for cmd in DENY_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)),
            "{cmd:?}: engine must deny when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        let id = diff
            .rule_id
            .unwrap_or_else(|| panic!("{cmd:?}: decision not attributed to a rule id"));
        assert!(
            toml.contains(&format!("id = \"{id}\""))
                || toml.contains(&format!("id       = \"{id}\"")),
            "{cmd:?}: rule id {id:?} is not defined in rules/rm.toml"
        );
    }
}

/// 3. The legacy top-level rm judgment `analyze_rm` is gone (definition and
///    every call site). rm.rs also hosts path-harm helpers, so only the judgment
///    function itself is asserted. Never vacuous: a read must be non-empty.
#[test]
fn legacy_rm_judgment_removed() {
    let rm = crate_path("src/detect/rm.rs");
    match fs::read_to_string(&rm) {
        Ok(src) => {
            assert!(!src.trim().is_empty(), "{rm:?} is empty (vacuous)");
            assert!(
                !src.contains("fn analyze_rm("),
                "legacy fn analyze_rm still defined in rm.rs"
            );
            assert!(
                !src.contains("analyze_rm("),
                "rm.rs still calls analyze_rm("
            );
        }
        Err(_) => {
            let d = fs::read_to_string(crate_path("src/detect.rs")).expect("detect.rs");
            assert!(
                !d.contains("mod rm;"),
                "rm.rs missing but `mod rm;` remains"
            );
        }
    }
    let d = fs::read_to_string(crate_path("src/detect.rs")).expect("detect.rs");
    assert!(!d.trim().is_empty());
    assert!(
        !d.contains("analyze_rm,") && !d.contains("analyze_rm("),
        "detect.rs still imports/calls analyze_rm"
    );
}
