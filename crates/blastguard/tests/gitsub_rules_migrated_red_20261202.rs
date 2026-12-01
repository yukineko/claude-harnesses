#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (gitsub-migrate, 2026-12-02): the git sub-judgments in
//! `src/detect/git_unmerged.rs` (branch -D / worktree remove --force),
//! `git_stage.rs` (whole-tree stage) and `git_apply_patch.rs` (git apply
//! patch bodies) must be decided by declarative rules through the engine
//! (extending rules/git.toml or a new family: the implementer chooses), not
//! by the legacy modules.
//!
//! Parity oracle (existing tests, NOT duplicated):
//! `ask_learning_r2_contract.rs`, `audit_b_memory_rules_20261107.rs`,
//! `backlog_20261128_detector_wrapper_whole_tree_stage.rs`,
//! `backlog_20261116_git_apply_patch_known_gaps.rs`. This file only asserts
//! WHO decides.
//!
//! DOES NOT PROVE: repo-state-dependent verdicts (merged vs unmerged branch,
//! dirty vs clean worktree), reason text, subagent hardening.

use blastguard::model::Decision;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::{Path, PathBuf};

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

#[allow(dead_code)]
fn rs_files(_dir: &Path, _out: &mut Vec<PathBuf>) {}

/// Same patch constant as `backlog_20261116_git_apply_patch_known_gaps.rs`
/// line 96 (VERBATIM).
const PATCH: &str = "diff --git a/run.sh b/run.sh\nnew file mode 100644\n--- /dev/null\n+++ b/run.sh\n@@ -0,0 +1 @@\n+chmod 777 /etc/hosts\n";

/// Refuse rows (all state-independent argv verdicts), VERBATIM:
/// - `git branch -D main`: ask_learning_r2_contract.rs:169 (DANGEROUS table)
/// - `git worktree remove --force`: audit_b_memory_rules_20261107.rs:604
///   (`t1b_f6_missing_operand_is_ask`, expected "ask")
/// - `git add -A`, `git add --all`:
///   backlog_20261128_detector_wrapper_whole_tree_stage.rs:131 (Ask)
fn rows() -> Vec<(&'static str, String)> {
    vec![
        ("unmerged", "git branch -D main".to_string()),
        ("unmerged", "git worktree remove --force".to_string()),
        ("stage", "git add -A".to_string()),
        ("stage", "git add --all".to_string()),
        // backlog_20261116_git_apply_patch_known_gaps.rs:106
        // (`control_base_shape_git_apply_then_sh_is_not_allow`)
        ("apply", format!("git apply <<'EOF'\n{PATCH}EOF\nsh run.sh")),
    ]
}

#[test]
fn git_unmerged_stage_apply_refused_by_engine_rule_with_id() {
    let toml = all_rules_text();
    for (grp, cmd) in rows() {
        let (fin, diff) = compose_detect(&cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_) | Decision::Ask(_)),
            "[{grp}] {cmd:?}: engine must refuse when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("[{grp}] {cmd:?}: no shadow diff"));
        let id = diff
            .rule_id
            .unwrap_or_else(|| panic!("[{grp}] {cmd:?}: not attributed to a rule id"));
        assert!(
            defines_id(&toml, &id),
            "[{grp}] {cmd:?}: rule id {id:?} not defined in any rules/*.toml"
        );
    }
}

#[test]
fn legacy_git_unmerged_module_removed() {
    assert!(
        !mod_declared("git_unmerged"),
        "`mod git_unmerged;` still declared"
    );
    assert!(!crate_path("src/detect/git_unmerged.rs").exists());
}

#[test]
fn legacy_git_stage_module_removed() {
    assert!(
        !mod_declared("git_stage"),
        "`mod git_stage;` still declared"
    );
    assert!(!crate_path("src/detect/git_stage.rs").exists());
}

#[test]
fn legacy_git_apply_patch_module_removed() {
    assert!(
        !mod_declared("git_apply_patch"),
        "`mod git_apply_patch;` still declared"
    );
    assert!(!crate_path("src/detect/git_apply_patch.rs").exists());
}
