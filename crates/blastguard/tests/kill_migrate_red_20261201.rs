#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-01 (kill-migrate): the kill family must be decided by
//! `rules/kill.toml` through the rule engine, not by `detect/kill.rs`.
//!
//! Parity oracle (NOT duplicated here; must keep passing unchanged):
//! `tests/kill_all_pid_e93d3701.rs` (Deny/Allow verdicts of kill forms) and
//! `tests/process_group_kill_needs_dashdash_20261113.rs` (source scan of
//! `Command::new("kill")` sites; no verdict, but must stay green).
//! This file only encodes what those cannot: the deciding SOURCE.

use blastguard::facts::kill::extract;
use blastguard::model::Decision;
use blastguard::ruleengine::{Facts, Family, Outcome, MIGRATED_FAMILIES};
use blastguard::shadow::evaluate_bundled_gated;

const REASON: &str = "kill aimed at pid -1 signals every process the user owns (system harm)";

/// Command strings taken verbatim from
/// `tests/kill_all_pid_e93d3701.rs::kill_all_variants_deny`.
const DENY_CMDS: &[&str] = &[
    "kill -9 -1",
    "kill -- -1",
    "kill -s KILL -1",
    "kill -KILL -1",
    "kill -SIGKILL -1",
    "kill -n 9 -1",
    "kill --signal KILL -1",
    "kill --signal=KILL -1",
    "kill -sKILL -1",
    "kill -TERM -- -1",
    "kill -1 -1",
    "kill -9 -01",
    "kill 1234 -1",
    "kill -9 '-1'",
    "/bin/kill -9 -1",
    "kill -9 -1 2>/dev/null",
];

#[test]
fn kill_is_a_migrated_family() {
    assert!(
        MIGRATED_FAMILIES.contains(&Family::Kill),
        "MIGRATED_FAMILIES = {MIGRATED_FAMILIES:?} must contain Family::Kill"
    );
}

#[test]
fn pid_minus_one_deny_is_decided_by_engine_rule_kill_all() {
    // Source: tests/kill_all_pid_e93d3701.rs::kill_all_variants_deny
    for cmd in DENY_CMDS {
        let facts = Facts {
            kill: extract(cmd),
            ..Facts::absent()
        };
        let (outcome, rule_id) = evaluate_bundled_gated(&facts);
        match outcome {
            Outcome::Covered(Decision::Deny(reason)) => {
                assert!(
                    reason.starts_with(REASON)
                        && reason.contains(blastguard::model::SYSTEM_HARM_MARK),
                    "{cmd}: {reason}"
                );
            }
            other => panic!("{cmd}: engine must Deny via kill-all, got {other:?}"),
        }
        assert_eq!(rule_id.as_deref(), Some("kill-all"), "{cmd}");
    }
}

#[test]
fn detect_kill_rs_no_longer_holds_the_pid_minus_one_judgment() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/detect/kill.rs");
    if !path.exists() {
        // Explicit absence: the file is gone, so the judgment is gone. The
        // module declaration and call site must be gone too.
        let detect_rs = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/detect.rs"),
        )
        .expect("src/detect.rs must be readable");
        assert!(
            !detect_rs.contains("mod kill;"),
            "detect.rs still declares mod kill"
        );
        return;
    }
    let src = std::fs::read_to_string(&path).expect("detect/kill.rs must be readable");
    assert!(
        !src.trim().is_empty(),
        "detect/kill.rs read as empty; refusing to pass vacuously"
    );
    for needle in [
        "Decision::Deny",
        "KILL_ALL_REASON",
        "fn kill_all_processes",
        "fn is_all_processes_pid",
    ] {
        assert!(
            !src.contains(needle),
            "detect/kill.rs still contains the kill judgment: `{needle}`"
        );
    }
}
