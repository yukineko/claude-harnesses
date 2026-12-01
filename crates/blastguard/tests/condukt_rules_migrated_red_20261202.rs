#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (condukt-migrate, 2026-12-02): the autonomy self-grant refusal
//! (`src/detect/condukt.rs`, `AUTONOMY_SELF_GRANT`) and the Known-Allow
//! predicate (`src/detect/known_allow.rs`) must be decided by declarative
//! rules / facts through the rule engine, not by the legacy hand-written
//! modules.
//!
//! Parity oracle (existing tests, NOT duplicated; they keep asserting the
//! verdicts): `tests/backlog_scout_20261112_s1_autonomy_set_human_only.rs`,
//! `tests/ast_effect_rules_20261117.rs`, `tests/s6_4_truncate_retire_20261120.rs`,
//! `tests/s6_5_dd_retire_20261120.rs`, `tests/s6_6_tee_retire_20261120.rs`.
//! This file only asserts what they cannot: WHO decides.
//!
//! DOES NOT PROVE: the Ask/Deny reason text, subagent hardening of Ask to
//! Deny, the env-prefix variants beyond the two rows below, or that
//! `known_allow` answers the same for every Table B target (the s6_* files do).

use blastguard::detect::detect;
use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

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
    assert!(!text.trim().is_empty(), "rules/*.toml read empty");
    text
}

fn defines_id(toml: &str, id: &str) -> bool {
    toml.lines().any(|l| {
        let l = l.trim();
        l.strip_prefix("id")
            .map(|r| r.trim_start())
            .and_then(|r| r.strip_prefix('='))
            .map(|r| r.trim() == format!("\"{id}\""))
            .unwrap_or(false)
    })
}

/// True when `src/detect.rs` declares `mod <name>;` (any visibility).
fn mod_declared(name: &str) -> bool {
    let src = fs::read_to_string(crate_path("src/detect.rs")).expect("src/detect.rs");
    assert!(!src.trim().is_empty(), "src/detect.rs read empty");
    assert!(
        src.contains("mod ast;"),
        "src/detect.rs scan sanity: no `mod ast;`"
    );
    let want = format!("mod {name};");
    src.lines().any(|l| {
        let l = l.trim();
        let l = l.strip_prefix("pub(crate) ").unwrap_or(l);
        let l = l.strip_prefix("pub(super) ").unwrap_or(l);
        let l = l.strip_prefix("pub ").unwrap_or(l);
        l == want
    })
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for ent in fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read dir {dir:?}: {e}")) {
        let p = ent
            .unwrap_or_else(|e| panic!("dir entry in {dir:?}: {e}"))
            .path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

/// Rows whose verdict is an Ask (interactive main session): existing
/// `backlog_scout_20261112_s1_autonomy_set_human_only.rs` line 68 `ON` and
/// line 69 `ENV_ANSWER`, asserted there `assert_ne!(d, "allow")` for
/// `check(.., false, false)` and Deny for the subagent. VERBATIM.
const SELF_GRANT_ROWS: &[&str] = &[
    "condukt state autonomy-set on",
    "CONDUKT_AUTONOMOUS=1 condukt policy answer --id q1 --choice yes",
];

/// With the legacy verdict faked to Allow, the final decision must still
/// refuse and the diff must name a rule id defined in some `rules/*.toml`:
/// only the engine can supply that.
#[test]
fn autonomy_self_grant_refused_by_engine_rule_with_id() {
    let toml = all_rules_text();
    for cmd in SELF_GRANT_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_) | Decision::Ask(_)),
            "{cmd:?}: engine must refuse when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        let id = diff
            .rule_id
            .unwrap_or_else(|| panic!("{cmd:?}: decision not attributed to a rule id"));
        assert!(
            defines_id(&toml, &id),
            "{cmd:?}: rule id {id:?} is not defined in any rules/*.toml"
        );
    }
}

/// The legacy autonomy module is gone: no `mod condukt;`, no file, no fn.
#[test]
fn legacy_condukt_autonomy_module_removed() {
    assert!(
        !mod_declared("condukt"),
        "src/detect.rs still declares `mod condukt;`"
    );
    assert!(
        !crate_path("src/detect/condukt.rs").exists(),
        "src/detect/condukt.rs still exists"
    );
    let mut files = Vec::new();
    rs_files(&crate_path("src"), &mut files);
    assert!(
        files.len() > 20,
        "src scan found only {} files",
        files.len()
    );
    let offenders: Vec<_> = files
        .iter()
        .filter(|f| {
            fs::read_to_string(f)
                .unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"))
                .contains("fn autonomy_env_prefix(")
        })
        .collect();
    assert!(offenders.is_empty(), "legacy fn present: {offenders:#?}");
}

/// The legacy Known-Allow predicate module is gone (the predicate lives in
/// `facts/` and is consumed by rules, as `tee.known_allow` already is).
#[test]
fn legacy_known_allow_module_removed() {
    assert!(
        !mod_declared("known_allow"),
        "src/detect.rs still declares `mod known_allow;`"
    );
    assert!(
        !crate_path("src/detect/known_allow.rs").exists(),
        "src/detect/known_allow.rs still exists"
    );
}

/// Parity (Allow side; passes today and must keep passing): scratch targets
/// stay Allow end to end. VERBATIM from `tests/ast_effect_rules_20261117.rs`
/// line 619 (`b5_tee_scratch_allows`, `allow("b5teescr", ..)`) and line 651
/// (`b5_redirect_truncate_scratch_allows`, `allow("b5gtscr", ..)`).
#[test]
fn known_allow_scratch_rows_stay_allow() {
    for cmd in [
        "echo hi | tee /tmp/bg-s2-sentinel-tee",
        "echo hi > /tmp/bg-s2-sentinel-redir",
    ] {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        assert_eq!(d, Decision::Allow, "{cmd:?}");
    }
}
