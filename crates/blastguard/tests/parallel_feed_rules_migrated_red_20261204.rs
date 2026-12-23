#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-r2-parallel-feed, 2026-12-04): catalog row R2
//! (docs/specs/blastguard-family-catalog.md: "FindXargs を通らない直書き
//! (`parallel_feed_decision`)") — a `parallel` / `sem` stage fed through a pipe
//! must be decided by declarative rules in the already-migrated FindXargs family
//! (`rules/find_xargs.toml`, evaluated through the rule engine), not by the
//! hand-written `Decision::deny(..)` / `Decision::ask(..)` sites in
//! `parallel_feed_decision` (`src/detect/find_xargs.rs`; measured at rev
//! edfed963c by `grep -n "parallel_feed_decision" src/detect/find_xargs.rs`:
//! fn at :701, Deny at :716, Ask at :721).
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - Family: the existing `Family::FindXargs`, rules in `rules/find_xargs.toml`
//!   (no new family, no new rules file).
//! - Facts: `tool = "parallel"` (both `parallel` and its alias `sem`),
//!   `exec.site = "feed"`, class key `parallel.feed_classes` with the words
//!   `programs` (the piped items are fed to an interpreter as its program:
//!   `parallel::piped_items_are_programs`) and `code` (the pipe feeds code but
//!   the items are not established programs: `parallel::piped_code` only).
//!   The reason text is the placeholder `{parallel.detail}`.
//! - Rule ids: `parallel-feed-programs-deny` (decision = "deny") and
//!   `parallel-feed-code-ask` (decision = "ask").
//! - `parallel_feed_decision` may still extract facts, but its body must no
//!   longer construct `Decision::deny(` / `Decision::ask(` /
//!   `Decision::deny_system_harm(`; the verdict and rule id come from the engine.
//!
//! Parity oracle: `PARITY` below holds the verdicts measured on this tree
//! (edfed963c) through `blastguard::detect::detect`; they must stay identical.
//! Existing suites that keep asserting related verdicts and are not duplicated:
//! `tests/backlog_20261202_sem_stdin_commands.rs`, `tests/holes_r2c_red_20261202.rs`.
//!
//! DOES NOT PROVE: that the reason TEXT is unchanged (parity compares verdict class
//! only; no system-harm marker is asserted, none is present on the parallel
//! feed Deny today);
//! that the xargs-feed `deny_system_harm` at `placed_paths_feed` (:783, the
//! `xargs rm` feed, already attributed by rule `xargs-feed-system`) is
//! attributed — that site is not part of `parallel_feed_decision` and is not
//! asserted here; that forms other than the listed ones keep their verdict (the
//! list is representative, not exhaustive); that `parallel::piped_code` /
//! `piped_items_are_programs` classify correctly (their own tests); that the
//! shadow diff / learned-Allow layers are unaffected.

use blastguard::detect::detect;
use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&json!({ "command": cmd })))
}

fn class(d: &Decision) -> &'static str {
    match d {
        Decision::Allow => "allow",
        Decision::Deny(_) => "deny",
        Decision::Ask(_) => "ask",
    }
}

/// Source text of `fn parallel_feed_decision` (up to its closing `\n}\n`).
fn feed_fn_body() -> String {
    let src = read_src("src/detect/find_xargs.rs");
    let start = src
        .find("fn parallel_feed_decision")
        .expect("fn parallel_feed_decision not found in src/detect/find_xargs.rs");
    let rest = &src[start..];
    let end = rest
        .find("\n}\n")
        .expect("parallel_feed_decision body unterminated");
    rest[..end].to_string()
}

/// (command, expected verdict class). Verdicts measured on edfed963c.
const PARITY: &[(&str, &str)] = &[
    ("echo 'rm -rf ~' | parallel", "deny"),
    ("echo 'rm -rf ~' | sem", "deny"),
    ("echo rm -rf / | parallel", "deny"),
    ("printf '%s\\n' a | parallel --pipe sh", "ask"),
    ("echo hi | parallel echo {}", "allow"),
    // Re-anchored (backlog 64112b0b): was "ask". docs/specs/blastguard-policy.md
    // 2026-12-08 ruling 「PermissionのAskは根絶が目標」 (also "Ask は存在しない":
    // Ask always resolves to Deny or Allow). The verdict comes from the `rm`
    // operand placement (`{}`), not from the feed rules; it is now Deny.
    ("cat list | parallel rm {}", "deny"),
    ("echo hi | sem echo {}", "allow"),
    ("parallel echo ::: a b c", "allow"),
];

/// GREEN today: verdict classes the migration must preserve.
#[test]
fn parallel_feed_verdict_parity() {
    let mut report = Vec::new();
    let mut bad = Vec::new();
    for (cmd, want) in PARITY {
        let d = verdict(cmd);
        report.push(format!("{cmd:?} -> {} ({d:?})", class(&d)));
        if class(&d) != *want {
            bad.push(format!("{cmd:?}: want {want}, got {d:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "parity mismatch: {bad:#?}\nall measured:\n{}",
        report.join("\n")
    );
}

/// GREEN today: the system-path feeds stay a Deny for both `parallel` and `sem`.
#[test]
fn parallel_feed_system_harm_stays_deny() {
    for cmd in [
        "echo rm -rf / | parallel",
        "echo 'rm -rf ~' | parallel",
        "echo 'rm -rf ~' | sem",
    ] {
        let d = verdict(cmd);
        assert!(
            matches!(d, Decision::Deny(_)),
            "{cmd:?} must stay Deny, got {d:?}"
        );
    }
}

/// RED: the rules text defines both fixed ids with the right decisions, matching
/// `tool = "parallel"` and the fixed fact key.
#[test]
fn rules_define_parallel_feed_ids() {
    let toml = read_src("rules/find_xargs.toml");
    for (id, decision) in [
        ("parallel-feed-programs-deny", "deny"),
        ("parallel-feed-code-ask", "ask"),
    ] {
        let at = toml
            .find(&format!("id       = \"{id}\""))
            .or_else(|| toml.find(&format!("id = \"{id}\"")))
            .unwrap_or_else(|| panic!("rules/find_xargs.toml defines no rule id {id:?}"));
        let block_end = toml[at..].find("[[rule]]").map_or(toml.len(), |n| at + n);
        let block = &toml[at..block_end];
        assert!(
            block.contains(&format!("decision = \"{decision}\"")),
            "{id}: decision must be {decision}; block:\n{block}"
        );
        assert!(
            block.contains("tool = \"parallel\""),
            "{id}: must match tool = \"parallel\"; block:\n{block}"
        );
        assert!(
            block.contains("parallel.feed_classes"),
            "{id}: must match fact key parallel.feed_classes; block:\n{block}"
        );
    }
    assert!(
        toml.contains("{parallel.detail}"),
        "rules must use the {{parallel.detail}} placeholder for the reason"
    );
}

/// RED: with the legacy verdict faked to Allow, the engine alone must still
/// Deny / Ask these, attributed to the fixed rule ids.
#[test]
fn engine_decides_parallel_feed_with_rule_id() {
    let toml = read_src("rules/find_xargs.toml");
    for (cmd, want_class, want_id) in [
        (
            "echo 'rm -rf ~' | parallel",
            "deny",
            "parallel-feed-programs-deny",
        ),
        (
            "echo 'rm -rf ~' | sem",
            "deny",
            "parallel-feed-programs-deny",
        ),
    ] {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert_eq!(
            class(&fin),
            want_class,
            "{cmd:?}: engine must decide when legacy says Allow; final={fin:?}"
        );
        let id = diff
            .unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"))
            .rule_id
            .unwrap_or_else(|| panic!("{cmd:?}: decision not attributed to a rule id"));
        assert_eq!(id, want_id, "{cmd:?}: wrong rule id");
        assert!(
            toml.contains(&format!("\"{id}\"")),
            "{cmd:?}: id {id:?} is not defined in rules/find_xargs.toml"
        );
    }
}

/// RED: the hand-written Decision sites are gone from `parallel_feed_decision`.
#[test]
fn legacy_parallel_feed_decision_sites_removed() {
    let body = feed_fn_body();
    for needle in [
        "Decision::deny(",
        "Decision::ask(",
        "Decision::deny_system_harm(",
        "user ruling 2026-12-02",
    ] {
        assert!(
            !body.contains(needle),
            "parallel_feed_decision still contains {needle:?}"
        );
    }
}
