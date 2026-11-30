#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED(readonly-migrate): the `readonly` family (`src/detect/readonly.rs`: read-only
//! allowances, ack/ag pager + exec-flag handling, `EMPTY_VALUE_EXEMPT_ENV_VARS`) must be
//! decided by `rules/readonly.toml` through the rule engine; the legacy judgment fns go away.
//! Spec: docs/specs/blastguard-declarative-rules.md. Written by an agent other than the
//! implementer (CLAUDE.md 2(a)).
//!
//! PARITY ORACLE (verdict equality is NOT re-asserted here; the existing tests do that and
//! must stay green through the migration, user ruling 2026-12-01: Deny/Allow preserved,
//! Ask may increase):
//! - tests/backlog_20261121_ag_ack_pager_protected.rs
//! - tests/backlog_20261122_ack_pager_env_protected.rs
//! - tests/backlog_20261122_ack_pager_env_forms.rs
//! - tests/backlog_20261122_ack_pager_empty_value_fp.rs
//! - tests/backlog_20261122_ack_pager_exported_earlier_segment.rs
//! - tests/rules_table_migration_red_20261130.rs (the EMPTY_VALUE_EXEMPT row / shape fn gone)
//! - also touching readonly.rs: tests/grep_pattern_word_fp_20261120.rs,
//!   tests/backlog_20261122_relink_data_argv_controls.rs, tests/verifier_3de4729f_20261128.rs
//!
//! WHAT THIS FILE PROVES (and only this): the family exists in the engine and is migrated;
//! for verbatim oracle commands the decision source is the engine with a rule id from
//! `rules/readonly.toml`; the legacy judgment is gone.
//!
//! WHAT IT DOES NOT PROVE: any verdict value (the oracle files do), nor that the rule table
//! is complete beyond the sampled commands.

use blastguard::model::Decision;
use blastguard::ruleengine::{Family, RuleSet, MIGRATED_FAMILIES};
use blastguard::shadow::compose_detect;

/// Verbatim commands from existing readonly verdict tests.
const ORACLE_COMMANDS: &[(&str, &str)] = &[
    // backlog_20261121_ag_ack_pager_protected.rs :: ag_pager_space_form_is_not_allow
    ("ag --pager sh pat .githooks/pre-commit", "ag --pager"),
    // backlog_20261121_ag_ack_pager_protected.rs :: control_ack_without_pager_protected_operand_is_allow
    ("ack pat .githooks/pre-commit", "ack plain"),
    // backlog_20261122_ack_pager_env_protected.rs (prefix form)
    (
        "ACK_PAGER=sh ack pat .githooks/pre-commit",
        "ACK_PAGER prefix",
    ),
    // backlog_20261122_ack_pager_env_protected.rs (env wrapper form)
    (
        "env ACK_PAGER=sh ack pat .githooks/pre-commit",
        "env ACK_PAGER",
    ),
    // backlog_20261122_ack_pager_empty_value_fp.rs :: empty_ack_pager_prefix_protected_operand_is_allow
    ("ACK_PAGER= ack pat .githooks/pre-commit", "empty ACK_PAGER"),
    // backlog_20261122_ack_pager_exported_earlier_segment.rs
    (
        "export ACK_PAGER=sh; ack pat .githooks/pre-commit",
        "export earlier segment",
    ),
];

fn rules_path() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("rules/readonly.toml")
}

fn read_nonempty(p: &std::path::Path) -> String {
    let s = std::fs::read_to_string(p).unwrap_or_else(|e| {
        panic!(
            "cannot read {} (cannot determine is not a pass): {e}",
            p.display()
        )
    });
    assert!(
        !s.trim().is_empty(),
        "{} is empty (vacuous read)",
        p.display()
    );
    s
}

#[test]
fn readonly_family_is_migrated_and_covered_by_bundled_rules() {
    assert!(
        MIGRATED_FAMILIES.contains(&Family::Readonly),
        "Family::Readonly must be in MIGRATED_FAMILIES, got {MIGRATED_FAMILIES:?}"
    );
    let rs = RuleSet::bundled();
    assert!(
        rs.load_error().is_none(),
        "bundled rules failed to load: {:?}",
        rs.load_error()
    );
    assert!(
        rs.covers(Family::Readonly),
        "bundled RuleSet must cover Family::Readonly"
    );
}

#[test]
fn readonly_rules_file_has_rules() {
    let toml = read_nonempty(&rules_path());
    assert!(
        toml.contains("[[rule]]") || toml.contains("[[rules]]"),
        "rules/readonly.toml declares no rules"
    );
}

#[test]
fn oracle_commands_are_decided_by_engine_with_readonly_rule_id() {
    let toml = read_nonempty(&rules_path());
    let mut bad = Vec::new();
    for (cmd, label) in ORACLE_COMMANDS {
        // Feed a sentinel legacy verdict that differs from any plausible engine verdict
        // (try both Allow and Deny): a ShadowDiff is only produced when the engine's own
        // verdict differs from legacy, and its rule_id names the deciding rule.
        let mut ids = Vec::new();
        for legacy in [Decision::Allow, Decision::Deny("sentinel-legacy".into())] {
            let (_final, diff) = compose_detect(cmd, legacy, None);
            if let Some(d) = diff {
                if let Some(id) = d.rule_id {
                    ids.push(id);
                }
            }
        }
        let ok = ids
            .iter()
            .any(|id| !id.is_empty() && toml.contains(&format!("\"{id}\"")));
        if !ok {
            bad.push(format!(
                "{label}: {cmd:?} -> rule ids seen {ids:?}, none declared in rules/readonly.toml"
            ));
        }
    }
    assert!(
        bad.is_empty(),
        "engine is not the decision source:\n{}",
        bad.join("\n")
    );
}

#[test]
fn legacy_readonly_judgment_is_gone() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/detect/readonly.rs");
    if src.exists() {
        let body = read_nonempty(&src);
        assert!(
            !body.contains("Decision::"),
            "src/detect/readonly.rs still constructs/returns Decision:: (legacy judgment not removed)"
        );
    } else {
        let det =
            read_nonempty(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/detect.rs"));
        assert!(
            !det.contains("mod readonly;"),
            "readonly.rs is missing but detect.rs still declares `mod readonly;`"
        );
    }
}
