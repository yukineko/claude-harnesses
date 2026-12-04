//! RED (2026-12-01): the `gh` family must be decided by declarative rules
//! (`rules/gh.toml`) evaluated by the ruleengine; code only extracts facts and the
//! legacy judgment in `src/detect/gh.rs` is removed.
//!
//! The parity oracle for verdicts is the EXISTING tests (not re-invented here):
//!   - tests/gh_classes.rs   (r_*, m_*, api_*, u_* : Allow / Ask expectations)
//!   - tests/gha_workflows.rs (gh run/workflow/cache GHA observation vs execution)
//!   - tests/memory_rules.rs, tests/env_exec_vars_followup_675eb991.rs,
//!     tests/backlog_scout_20261112_s3_s4_readonly_fp.rs,
//!     tests/shell_parser_differential_corpus_20261115.rs (gh-containing commands)
//!   - src/detect.rs / src/detect/ast/shape.rs inline tests mentioning gh
//!
//! This file asserts only what those cannot express: WHO decides (engine + rule id)
//! and that the legacy judgment code is gone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use blastguard::model::Decision;
use blastguard::ruleengine::{Outcome, MIGRATED_FAMILIES};
use blastguard::shadow::{compose_detect, ShadowDiff};
use std::path::PathBuf;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read_nonempty(rel: &str) -> String {
    let p = crate_dir().join(rel);
    let s =
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()));
    assert!(
        !s.trim().is_empty(),
        "{} is empty (never pass on an empty read)",
        p.display()
    );
    s
}

/// Run the bundled engine on `command` and return the engine's ShadowDiff. The legacy
/// decision is a sentinel of each rank in turn so a diff (which exposes the rule id and
/// engine outcome) is produced whatever the engine decides.
fn engine_view(command: &str) -> ShadowDiff {
    for legacy in [
        Decision::Allow,
        Decision::Ask("sentinel".to_string()),
        Decision::Deny("sentinel".to_string()),
    ] {
        let (_final, diff) = compose_detect(command, legacy, None);
        if let Some(d) = diff {
            return d;
        }
    }
    panic!("engine produced no outcome for {command:?} (family not migrated: NotCovered)");
}

fn rule_ids_in_gh_toml() -> Vec<String> {
    read_nonempty("rules/gh.toml")
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix("id")?.trim_start().strip_prefix('=')?.trim();
            Some(rest.trim_matches('"').to_string())
        })
        .collect()
}

#[test]
fn gh_family_is_in_migrated_families() {
    let names: Vec<String> = MIGRATED_FAMILIES.iter().map(|f| format!("{f:?}")).collect();
    assert!(
        names.iter().any(|n| n == "Gh"),
        "MIGRATED_FAMILIES must contain the Gh family; got {names:?}"
    );
}

#[test]
fn gh_rules_file_exists_and_has_rules() {
    let ids = rule_ids_in_gh_toml();
    assert!(
        !ids.is_empty(),
        "rules/gh.toml must declare at least one rule id"
    );
}

/// (command, expected is Allow). Commands are verbatim from existing tests.
const CASES: &[(&str, bool, &str)] = &[
    // tests/gh_classes.rs::r_read_only_groups_allow
    (
        "gh pr list",
        true,
        "gh_classes.rs::r_read_only_groups_allow",
    ),
    // tests/gh_classes.rs::api_without_method_or_fields_allows
    (
        "gh api repos/o/r",
        true,
        "gh_classes.rs::api_without_method_or_fields_allows",
    ),
    // tests/gh_classes.rs::api_explicit_get_allows_even_with_fields
    (
        "gh api -X GET search/issues -f q=foo",
        true,
        "gh_classes.rs::api_explicit_get_allows_even_with_fields",
    ),
    // tests/gh_classes.rs::m_mutating_commands_ask_not_deny
    (
        "gh pr merge 12",
        false,
        "gh_classes.rs::m_mutating_commands_ask_not_deny",
    ),
    (
        "gh repo delete owner/repo --yes",
        false,
        "gh_classes.rs::m_mutating_commands_ask_not_deny",
    ),
    // tests/gh_classes.rs::api_mutating_methods_ask
    (
        "gh api -X POST repos/o/r/issues",
        false,
        "gh_classes.rs::api_mutating_methods_ask",
    ),
];

#[test]
fn gh_verdicts_come_from_engine_with_gh_toml_rule_id() {
    let ids = rule_ids_in_gh_toml();
    assert!(!ids.is_empty(), "rules/gh.toml must declare rule ids");
    let mut failures = Vec::new();
    for (cmd, want_allow, src) in CASES {
        let d = engine_view(cmd);
        let decided = match &d.engine {
            Outcome::Covered(dec) => dec.clone(),
            other => {
                failures.push(format!(
                    "{cmd:?} ({src}): engine outcome {other:?}, not Covered"
                ));
                continue;
            }
        };
        let ok_dec = if *want_allow {
            matches!(decided, Decision::Allow)
        } else {
            matches!(decided, Decision::Ask(_) | Decision::Deny(_))
        };
        if !ok_dec {
            failures.push(format!(
                "{cmd:?} ({src}): engine decided {decided:?}, want allow={want_allow}"
            ));
        }
        match &d.rule_id {
            Some(id) if ids.contains(id) => {}
            other => failures.push(format!(
                "{cmd:?} ({src}): rule_id {other:?} is not an id declared in rules/gh.toml"
            )),
        }
    }
    assert!(
        failures.is_empty(),
        "gh engine parity failures:\n{}",
        failures.join("\n")
    );
}

#[test]
fn legacy_gh_judgment_is_gone() {
    let gh = crate_dir().join("src/detect/gh.rs");
    match std::fs::read_to_string(&gh) {
        Ok(s) => {
            assert!(
                !s.trim().is_empty(),
                "src/detect/gh.rs exists but is empty; delete it instead"
            );
            assert!(
                !s.contains("Decision::"),
                "src/detect/gh.rs still contains legacy judgment (`Decision::`)"
            );
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let det = read_nonempty("src/detect.rs");
            assert!(
                !det.lines().any(|l| l
                    .trim_start()
                    .trim_start_matches("pub ")
                    .starts_with("mod gh;")),
                "src/detect/gh.rs is missing but src/detect.rs still declares `mod gh;`"
            );
        }
        Err(e) => panic!("cannot determine src/detect/gh.rs state: {e}"),
    }
}
