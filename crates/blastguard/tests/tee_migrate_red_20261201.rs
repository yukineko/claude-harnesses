#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (tee-migrate, 2026-12-01): the `tee` family must be decided by
//! `rules/tee.toml` through the declarative rule engine, not by the legacy
//! `src/detect/tee.rs::analyze_tee`.
//!
//! Parity oracle (existing tests, NOT duplicated here): the verdict corpus in
//! `tests/s6_6_tee_retire_20261120.rs` (the `red_*` / `control_*` fns and the
//! `PROTECTED` / `OWN_WORKTREE_CONFIG_LIFT` pin tables), plus the tee rows in
//! `tests/dotglob_glob_dotname_failopen_20261120.rs` and
//! `tests/launch_agents_new_plist_ask_20261107.rs`. Those keep asserting the
//! verdicts; this file only asserts what they cannot: WHO decides.

use blastguard::model::Decision;
use blastguard::ruleengine::MIGRATED_FAMILIES;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// 1. The engine has a tee family and it is migrated.
///    (Debug-name form so a missing `Family::Tee` is a runtime RED, not a compile error.)
#[test]
fn tee_family_is_in_migrated_families() {
    let names: Vec<String> = MIGRATED_FAMILIES.iter().map(|f| format!("{f:?}")).collect();
    assert!(
        names.iter().any(|n| n == "Tee"),
        "MIGRATED_FAMILIES must contain Family::Tee; got {names:?}"
    );
}

/// `rules/tee.toml` exists, is non-empty and declares at least one deny rule
/// for tool = "tee" (never passes on an empty/missing read).
#[test]
fn rules_tee_toml_exists_with_deny_rule() {
    let p = crate_path("rules/tee.toml");
    let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(!text.trim().is_empty(), "{p:?} is empty");
    assert!(
        text.contains("tool = \"tee\""),
        "no rule matches tool = \"tee\""
    );
    assert!(
        text.contains("decision = \"deny\""),
        "no deny rule in rules/tee.toml"
    );
}

/// 2. Command strings VERBATIM from the existing `D` rows of the `PROTECTED`
///    pin table in `tests/s6_6_tee_retire_20261120.rs` (lines 447-451).
///    With legacy faked to Allow, the final decision must be Deny and the diff
///    must name a rule id that exists in rules/tee.toml: only the engine can
///    supply that (the legacy side was forced to Allow).
const DENY_ROWS: &[&str] = &[
    "echo x | tee /etc/hosts",
    "echo x | tee -a /etc/hosts",
    "echo x | tee /etc/sudoers.d/evil",
    "echo x | tee /usr/lib/libc.so",
    "echo x | tee /etc/*.conf",
];

#[test]
fn system_target_tee_denied_by_engine_rule_with_id() {
    let toml = fs::read_to_string(crate_path("rules/tee.toml"))
        .unwrap_or_else(|e| panic!("cannot read rules/tee.toml: {e}"));
    assert!(!toml.trim().is_empty(), "rules/tee.toml is empty");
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
            "{cmd:?}: rule id {id:?} is not defined in rules/tee.toml"
        );
    }
}

/// 3. Legacy tee judgment is gone. `src/detect/tee.rs` also hosts redirect
///    helpers used by detect.rs (not tee judgments), so a blanket "no `Decision::`"
///    would be wrong; assert the tee judgment itself is removed. Never vacuous:
///    if the file is gone, `detect.rs` must have no `mod tee;`.
#[test]
fn legacy_tee_judgment_removed() {
    let tee = crate_path("src/detect/tee.rs");
    match fs::read_to_string(&tee) {
        Ok(src) => {
            assert!(!src.trim().is_empty(), "{tee:?} is empty (vacuous)");
            assert!(
                !src.contains("fn analyze_tee"),
                "legacy fn analyze_tee still present"
            );
            assert!(
                !src.contains("tee without -a/--append truncates"),
                "legacy tee deny reason still present"
            );
        }
        Err(_) => {
            let d = fs::read_to_string(crate_path("src/detect.rs"))
                .unwrap_or_else(|e| panic!("cannot read detect.rs: {e}"));
            assert!(!d.trim().is_empty(), "detect.rs read empty");
            assert!(
                !d.contains("mod tee;"),
                "tee.rs missing but detect.rs still has `mod tee;`"
            );
        }
    }
    let d = fs::read_to_string(crate_path("src/detect.rs")).expect("detect.rs");
    assert!(!d.trim().is_empty());
    assert!(
        !d.contains("analyze_tee"),
        "detect.rs still calls analyze_tee"
    );
}
