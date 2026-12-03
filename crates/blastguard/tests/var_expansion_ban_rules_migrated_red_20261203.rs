#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c3-var-expansion-ban, 2026-12-03): catalog family C3 VarExpansionBan
//! (docs/specs/blastguard-family-catalog.md, row C3: a Bash command that
//! `harness_core::shellexp::scan_command` finds `Forbidden`, user ruling
//! 2026-12-01) must be decided by a declarative rule through the rule engine
//! (`rules/var_expansion_ban.toml`), not by the hand-written sites:
//! `varexp_overlay` in `src/main.rs` (hook binary layer) building the Deny via
//! `rule_id::varexp_deny` in `src/rule_id.rs`.
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - `Family::VarExpansionBan`, listed in `ruleengine::MIGRATED_FAMILIES`, rules
//!   in `rules/var_expansion_ban.toml`, facts `tool = "var_expansion_ban"`.
//! - Facts: class key `varexp.classes`, value `forbidden`; the scan reason is the
//!   placeholder `{varexp.detail}`.
//! - Rule id (an `id = "..."` line in some `rules/*.toml`), exactly ONE rule:
//!   Deny: `varexp-forbidden`.
//! - `rule_id::VAREXP_REASON_PREFIX` may stay (it classifies reasons as
//!   `variable-expansion`); what must go is the code that BUILDS the Decision.
//!
//! Parity oracle (the existing behaviour, asserted by the hook-binary sanity and
//! control tests below, which are GREEN today and must stay GREEN): forbidden
//! expansions are Deny with the legacy reason text; `$HOME`, `$PWD`, `$?` stay
//! Allow. Other files that exercise the shellexp ban end to end are the parity
//! oracle for forms not listed here.
//!
//! This file only asserts WHO decides (rules text + legacy source removal) plus
//! hook-level verdict parity.
//!
//! DOES NOT PROVE: that the engine actually evaluates `varexp-forbidden` for a
//! given command. There is no public engine API for this family yet (no
//! `evaluate_var_expansion_ban`), and the hook output carries no rule id for it
//! (only the reason, which `rule_id::rule_id` classifies by text prefix), so the
//! attribution is checked only through the rules text, `MIGRATED_FAMILIES`, and
//! the absence of the legacy Decision-building code; that the Deny reason text
//! stays identical after migration beyond the prefix and fixed tail (sanity test
//! checks those only); that nested wrappers (`bash -c`, heredoc) are scanned the
//! same (shellexp's own tests); the set of forms shellexp forbids (harness-core's
//! tests); that the overlay still skips non-Bash tools and already-Denied
//! decisions.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const ID: &str = "varexp-forbidden";

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// Concatenation of every `rules/*.toml`.
fn all_rules() -> String {
    let mut files: Vec<PathBuf> = fs::read_dir(crate_path("rules"))
        .expect("rules dir")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let mut out = String::new();
    for f in files {
        out.push_str(&fs::read_to_string(&f).expect("read rule file"));
        out.push('\n');
    }
    out
}

fn id_line_value(line: &str) -> Option<String> {
    let r = line
        .trim()
        .strip_prefix("id")?
        .trim_start()
        .strip_prefix('=')?;
    Some(r.trim().trim_matches('"').to_string())
}

fn decision_of(toml: &str, id: &str) -> Option<String> {
    let mut in_block = false;
    for l in toml.lines() {
        let t = l.trim();
        if t == "[[rule]]" {
            in_block = false;
        }
        if id_line_value(l).as_deref() == Some(id) {
            in_block = true;
            continue;
        }
        if in_block {
            if let Some(r) = t.strip_prefix("decision") {
                let r = r.trim_start().strip_prefix('=')?;
                return Some(r.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// Feed a PreToolUse payload for a Bash `command` to the hook binary and return
/// its stdout. Every call gets a fresh CLAUDE_CODE_SESSION_ID so a repeated
/// request is not treated as a second-time override.
fn hook(command: &str) -> String {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let uniq = format!("c3varexp-{}-{n}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&uniq);
    let home = base.join("home");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(base.join("store")).unwrap();
    let payload = serde_json::json!({
        "session_id": uniq,
        "cwd": base.display().to_string(),
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .current_dir(&base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CLAUDE_PROJECT_DIR", &base)
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store"))
        .env("HOME", &home)
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_CODE_SESSION_ID", &uniq)
        .spawn()
        .expect("spawn blastguard");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = fs::remove_dir_all(&base);
    s
}

fn is_deny(stdout: &str) -> bool {
    stdout.contains("\"permissionDecision\":\"deny\"")
        || stdout.contains("\"permissionDecision\": \"deny\"")
}

/// GREEN today (sanity): the hook denies forbidden expansions with the legacy
/// reason text. Pins the verdict the migration must preserve.
#[test]
fn hook_denies_forbidden_expansions_with_legacy_reason() {
    for cmd in ["echo $FOO", "echo $(ls)", "echo `ls`", "ls ${FOO}"] {
        let out = hook(cmd);
        assert!(is_deny(&out), "{cmd:?} must be Deny, got: {out}");
        assert!(
            out.contains(
                "blastguard (shellexp): variable expansion / substitution is banned in Bash commands"
            ),
            "{cmd:?}: legacy reason prefix missing, got: {out}"
        );
        assert!(
            out.contains("Spell every path and value"),
            "{cmd:?}: legacy reason tail missing, got: {out}"
        );
    }
}

/// GREEN today (control): the allowed expansions are not denied by the ban.
#[test]
fn hook_does_not_deny_allowed_expansions() {
    for cmd in ["echo $HOME", "echo $PWD", "true; echo $?"] {
        let out = hook(cmd);
        assert!(
            !out.contains("variable expansion / substitution is banned"),
            "{cmd:?} must not be refused by the expansion ban, got: {out}"
        );
        assert!(!is_deny(&out), "{cmd:?} must not be Deny, got: {out}");
    }
}

/// GREEN today (control): a command with no expansion at all is not refused.
#[test]
fn hook_does_not_deny_plain_command() {
    let out = hook("echo hello");
    assert!(!is_deny(&out), "plain echo must not be Deny, got: {out}");
}

#[test]
#[ignore = "RED until mig-c3-var-expansion-ban"]
fn rule_defined_as_deny_in_rules_toml() {
    let rules = all_rules();
    assert_eq!(
        decision_of(&rules, ID).as_deref(),
        Some("deny"),
        "rule id {ID:?} is not defined as decision = \"deny\" in rules/*.toml"
    );
    let n = rules
        .lines()
        .filter(|l| id_line_value(l).as_deref() == Some(ID))
        .count();
    assert_eq!(n, 1, "{ID:?} must be defined exactly once, found {n}");
}

#[test]
#[ignore = "RED until mig-c3-var-expansion-ban"]
fn rule_file_and_fixed_vocabulary_exist() {
    let path = crate_path("rules/var_expansion_ban.toml");
    let t = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("rules/var_expansion_ban.toml unreadable: {e}"));
    for needle in [
        "var_expansion_ban",
        "varexp.classes",
        "forbidden",
        "{varexp.detail}",
    ] {
        assert!(
            t.contains(needle),
            "rules/var_expansion_ban.toml lacks {needle:?}"
        );
    }
}

#[test]
#[ignore = "RED until mig-c3-var-expansion-ban"]
fn family_listed_in_migrated_families() {
    let m = read_src("src/ruleengine/mod.rs");
    let start = m
        .find("pub const MIGRATED_FAMILIES")
        .expect("MIGRATED_FAMILIES not found in src/ruleengine/mod.rs");
    let end = m[start..]
        .find("];")
        .expect("MIGRATED_FAMILIES unterminated")
        + start;
    assert!(
        m[start..end].contains("Family::VarExpansionBan"),
        "Family::VarExpansionBan is not listed in MIGRATED_FAMILIES"
    );
}

/// RED until the migration: the hand-written Decision builder is gone.
/// (`VAREXP_REASON_PREFIX` is deliberately NOT a needle: the classifier uses it.)
#[test]
#[ignore = "RED until mig-c3-var-expansion-ban"]
fn legacy_varexp_decision_sites_removed() {
    let rid = read_src("src/rule_id.rs");
    for needle in ["pub fn varexp_deny", "Spell every path and value"] {
        assert!(
            !rid.contains(needle),
            "src/rule_id.rs still contains {needle:?}"
        );
    }
    let main = read_src("src/main.rs");
    assert!(
        !main.contains("rule_id::varexp_deny"),
        "src/main.rs still builds the Deny via rule_id::varexp_deny"
    );
}
