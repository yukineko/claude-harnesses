#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (find-xargs-migrate, 2026-12-01): the `find` / `xargs` family must be
//! decided by `rules/find_xargs.toml` through the declarative rule engine, not
//! by the legacy judgment fns in `src/detect/find_xargs.rs`.
//!
//! Parity oracle (existing tests, NOT duplicated here; they keep asserting the
//! verdicts): `tests/scoped_destructive.rs` (find -delete / -exec rm rows,
//! system Deny and scoped Allow), `tests/verdict_path_probes.rs` (xargs rm -rf /),
//! `tests/substitution_stdin_exec.rs`, `tests/depth_limit_fail_open.rs`,
//! `tests/ast_effect_rules_20261117.rs`, `tests/egress_exec_closure.rs`,
//! `tests/backlog_20261113_payload_newline_other_paths.rs`,
//! `tests/backlog_audit_s02.rs`, `tests/backlog_68b1a9dc_abs_echo_consumers.rs`,
//! `tests/round2_bypass_closure.rs`, `tests/verifier2_ask_learning_20261128.rs`.
//! This file only asserts what they cannot: WHO decides.

use blastguard::model::Decision;
use blastguard::ruleengine::MIGRATED_FAMILIES;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// 1. The engine has a find/xargs family and it is migrated.
///    (Debug-name form so a missing variant is a runtime RED, not a compile error.)
#[test]
fn find_xargs_family_is_in_migrated_families() {
    let names: Vec<String> = MIGRATED_FAMILIES.iter().map(|f| format!("{f:?}")).collect();
    assert!(
        names.iter().any(|n| n == "FindXargs"),
        "MIGRATED_FAMILIES must contain Family::FindXargs; got {names:?}"
    );
}

#[test]
fn rules_find_xargs_toml_exists_with_deny_rule() {
    let p = crate_path("rules/find_xargs.toml");
    let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(!text.trim().is_empty(), "{p:?} is empty");
    assert!(
        text.contains("tool = \"find\"") && text.contains("tool = \"xargs\""),
        "rules must match both tool = \"find\" and tool = \"xargs\""
    );
    assert!(
        text.contains("decision = \"deny\""),
        "no deny rule in rules/find_xargs.toml"
    );
}

/// 2. Command strings VERBATIM from existing Deny rows:
///    `tests/scoped_destructive.rs` lines 363-364 and 475, and
///    `tests/verdict_path_probes.rs` line 217. With legacy faked to Allow the
///    final decision must still be Deny and the diff must name a rule id defined
///    in rules/find_xargs.toml: only the engine can supply that.
const DENY_ROWS: &[&str] = &[
    "find / -name '*.o' -delete",
    "find /usr -name x -delete",
    "find / -exec rm -rf {} +",
    "xargs rm -rf /",
];

#[test]
fn find_xargs_denied_by_engine_rule_with_id() {
    let toml = fs::read_to_string(crate_path("rules/find_xargs.toml"))
        .unwrap_or_else(|e| panic!("cannot read rules/find_xargs.toml: {e}"));
    assert!(!toml.trim().is_empty(), "rules/find_xargs.toml is empty");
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
        // 2026-12-11: a system-path target is now attributed to the shared system-harm mark
        // rule (rules/system_harm_mark.toml), which the engine applies to every command.
        let harm = fs::read_to_string(crate_path("rules/system_harm_mark.toml"))
            .unwrap_or_else(|e| panic!("cannot read rules/system_harm_mark.toml: {e}"));
        let defined = |t: &str| {
            t.contains(&format!("id = \"{id}\"")) || t.contains(&format!("id       = \"{id}\""))
        };
        assert!(
            defined(&toml) || defined(&harm),
            "{cmd:?}: rule id {id:?} is not defined in rules/find_xargs.toml or rules/system_harm_mark.toml"
        );
    }
}

/// 3. Legacy find/xargs judgment is gone. Never vacuous: if the file is gone,
///    `detect.rs` must have no `mod find_xargs;`. The judgment entry points
///    `analyze_find` / `analyze_xargs` / `xargs_pipe_feed` must not exist.
#[test]
fn legacy_find_xargs_judgment_removed() {
    let d = fs::read_to_string(crate_path("src/detect.rs")).expect("detect.rs");
    assert!(!d.trim().is_empty(), "detect.rs read empty");
    for name in ["analyze_find", "analyze_xargs", "xargs_pipe_feed"] {
        assert!(!d.contains(name), "detect.rs still references {name}");
    }
    match fs::read_to_string(crate_path("src/detect/find_xargs.rs")) {
        Ok(src) => {
            assert!(!src.trim().is_empty(), "find_xargs.rs read empty");
            for name in ["fn analyze_find", "fn analyze_xargs", "fn xargs_pipe_feed"] {
                assert!(!src.contains(name), "find_xargs.rs still defines `{name}`");
            }
        }
        Err(_) => assert!(
            !d.contains("mod find_xargs;"),
            "find_xargs.rs missing but detect.rs still has `mod find_xargs;`"
        ),
    }
}
