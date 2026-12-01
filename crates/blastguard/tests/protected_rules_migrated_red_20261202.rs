#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (protected-migrate, 2026-12-02): the protected-path judgment
//! (`src/detect/protected.rs` incl. `protected/`) and the Write/Edit tool
//! judgment (`src/detect/file_tool.rs`) must be decided by declarative rules
//! through the engine, not by the legacy modules.
//!
//! Parity oracle (existing tests, NOT duplicated): `round2_bypass_closure.rs`.
//! This file only asserts WHO decides.
//!
//! DOES NOT PROVE: reason text, Write/Edit rows being attributed to a rule id
//! (the shadow composer only takes a Bash command string, so the file-tool
//! side is pinned by parity + legacy-module removal only), subagent hardening.

use blastguard::detect::detect;
use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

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

/// Deny rows VERBATIM from `round2_bypass_closure.rs`
/// `unlink_and_rmdir_of_protected_paths_are_denied` lines 255-258
/// (`is_deny()`; the first two lines of the list, 254 `unlink` and 256
/// `unlink .claude/settings.json`, are included, `rmdir` ones too).
#[test]
fn protected_unlink_rmdir_denied_by_engine_rule_with_id() {
    let toml = all_rules_text();
    for cmd in [
        "unlink .githooks/pre-commit",
        "unlink .claude/settings.json",
        "rmdir .githooks",
        "rmdir .claude/hooks",
    ] {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)),
            "{cmd:?}: engine must deny when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        let id = diff
            .rule_id
            .unwrap_or_else(|| panic!("{cmd:?}: not attributed to a rule id"));
        assert!(
            defines_id(&toml, &id),
            "{cmd:?}: rule id {id:?} not defined in any rules/*.toml"
        );
    }
}

/// Parity (passes today, must keep passing): Write to a protected config is
/// Ask. `round2_bypass_closure.rs` line 72 (`controls_deny_side`):
/// `write(".claude/settings.json")` with `is_ask()`, where `write` (line 27)
/// is `detect("Write", {"file_path": path, "content": "x"})`.
#[test]
fn file_tool_write_protected_stays_ask() {
    let d = detect(
        "Write",
        Some(&json!({ "file_path": ".claude/settings.json", "content": "x" })),
    );
    assert!(d.is_ask(), "write settings.json must Ask, got {d:?}");
}

#[test]
fn legacy_protected_module_removed() {
    assert!(
        !mod_declared("protected"),
        "`mod protected;` still declared"
    );
    assert!(!crate_path("src/detect/protected.rs").exists());
    assert!(!crate_path("src/detect/protected").exists());
}

#[test]
fn legacy_file_tool_module_removed() {
    assert!(
        !mod_declared("file_tool"),
        "`mod file_tool;` still declared"
    );
    assert!(!crate_path("src/detect/file_tool.rs").exists());
}
