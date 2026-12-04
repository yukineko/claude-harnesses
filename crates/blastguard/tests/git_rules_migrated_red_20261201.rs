#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (git-migrate, 2026-12-01): the per-subcommand classification of `git`
//! (subcommand + flags -> decision) must be decided by `rules/git.toml`
//! through the declarative rule engine, not by the legacy
//! `src/detect/git.rs::analyze_git` / `analyze_git_words`. Path / repo-state
//! classification (worktree cleanliness, merged-ness, protected paths) may
//! stay in facts code in this first stage.
//!
//! Parity oracle (existing tests, NOT duplicated here): `high_blast_tier.rs`
//! (force-push / `+refspec` rows), `backlog_20261128_wrapper_force_push.rs`,
//! `backlog_20261128_push_delete_remote_branch.rs`,
//! `backlog_20261113_b1_reset_hard_clean_worktree.rs`,
//! `stash_drop_clear_allow_ruling_20261108.rs`,
//! `audit_b_memory_rules_20261107.rs` (branch -D), plus every other test under
//! tests/ and src/detect/tests that asserts a git verdict. Those keep asserting
//! the verdicts; this file only asserts what they cannot: WHO decides.

use blastguard::model::Decision;
use blastguard::ruleengine::MIGRATED_FAMILIES;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::{Path, PathBuf};

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// 1. The engine has a git family and it is migrated.
///    (Debug-name form so a missing `Family::Git` is a runtime RED, not a compile error.)
#[test]
fn git_family_is_in_migrated_families() {
    let names: Vec<String> = MIGRATED_FAMILIES.iter().map(|f| format!("{f:?}")).collect();
    assert!(
        names.iter().any(|n| n == "Git"),
        "MIGRATED_FAMILIES must contain Family::Git; got {names:?}"
    );
}

/// `rules/git.toml` exists, is non-empty and declares a rule for tool = "git"
/// that is not an allow (never passes on an empty/missing read).
#[test]
fn rules_git_toml_exists_with_refusing_rule() {
    let p = crate_path("rules/git.toml");
    let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(!text.trim().is_empty(), "{p:?} is empty");
    assert!(
        text.contains("tool = \"git\""),
        "no rule matches tool = \"git\""
    );
    assert!(
        text.contains("decision = \"ask\"") || text.contains("decision = \"deny\""),
        "no ask/deny rule in rules/git.toml"
    );
}

/// 2. Rows whose verdict is repo-state independent: existing
///    `high_blast_tier.rs::git_force_push_is_asked` and `git_force_refspec_is_asked`
///    assert `is_ask()` for exactly these command strings (VERBATIM). With the
///    legacy verdict faked to Allow, the final decision must still refuse
///    (Ask or Deny) and the diff must name a rule id defined in rules/git.toml:
///    only the engine can supply that.
const REFUSE_ROWS: &[&str] = &[
    "git push --force origin main",
    "git push -f origin main",
    "git push --force-with-lease",
    "git push origin +main",
];

#[test]
fn force_push_refused_by_engine_rule_with_id() {
    let toml = fs::read_to_string(crate_path("rules/git.toml"))
        .unwrap_or_else(|e| panic!("cannot read rules/git.toml: {e}"));
    assert!(!toml.trim().is_empty(), "rules/git.toml is empty");
    for cmd in REFUSE_ROWS {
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
            toml.contains(&format!("id = \"{id}\""))
                || toml.contains(&format!("id       = \"{id}\"")),
            "{cmd:?}: rule id {id:?} is not defined in rules/git.toml"
        );
    }
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read dir {dir:?}: {e}"));
    for ent in rd {
        let p = ent
            .unwrap_or_else(|e| panic!("dir entry in {dir:?}: {e}"))
            .path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

/// 3. Legacy git judgment is gone: no definition of `analyze_git` /
///    `analyze_git_words` and no call / import of them anywhere under src/.
///    Never vacuous: the scan must have read a non-trivial number of non-empty
///    files, including detect.rs.
#[test]
fn legacy_git_judgment_removed() {
    let mut files = Vec::new();
    rs_files(&crate_path("src"), &mut files);
    assert!(
        files.len() > 20,
        "src scan found only {} files",
        files.len()
    );
    let detect = fs::read_to_string(crate_path("src/detect.rs")).expect("detect.rs");
    assert!(!detect.trim().is_empty(), "detect.rs read empty");
    let mut offenders = Vec::new();
    for f in &files {
        let src = fs::read_to_string(f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
        for needle in [
            "fn analyze_git(",
            "fn analyze_git_words(",
            "analyze_git(",
            "analyze_git_words(",
            "analyze_git,",
        ] {
            if src.contains(needle) {
                offenders.push(format!("{}: {needle}", f.display()));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "legacy git judgment still present: {offenders:#?}"
    );
}
