#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (fileops-migrate, 2026-12-01): the per-command classification of the
//! fileops family (`cp`/`mv`/`install`/`ln`, `unlink`/`rmdir`/`touch`/`mkdir`,
//! `truncate`, `chmod`, `chown`/`chgrp`, `dd`) must be decided by
//! `rules/fileops.toml` through the declarative rule engine, not by the legacy
//! top-level judgment functions / inline `command_at.rs` arms. Path
//! classification (`fileops/write_targets.rs`, system paths, protected) may
//! stay in facts code in this first stage.
//!
//! Legacy judgment sites (read from src/detect/command_at.rs dispatch):
//! `analyze_copy_move` (+ `analyze_copy_move_expanded`) and `analyze_unlink_rmdir`
//! in fileops.rs, `analyze_dd` in rm.rs, and the inline `"truncate"`, `"chmod"`,
//! `verb @ ("chown" | "chgrp")` arms of command_at.rs.
//!
//! Parity oracle (existing tests, NOT duplicated here): `system_harm_bypass_round2_20261107.rs`,
//! `system_dir_copy_and_claude_home_subtrees.rs`, `s6_4_truncate_retire_20261120.rs`,
//! `s6_5_dd_retire_20261120.rs`, `scoped_destructive.rs`,
//! `home_asset_unlink_rmdir_and_opt_root.rs`, `cp_variable_destination_fail_open_20261113.rs`,
//! `backlog_20261119_ln_combined_short_t_symlink_harm.rs`,
//! `backlog_20261120_ln_no_deref_onto_system_dir_symlink_fp.rs`,
//! `backlog_20261120_relink_onto_system_symlink_fp.rs`, `relink_operands_20261112.rs`,
//! `relink_shapes_20261111.rs`, `subshell_paren_verb_9778927f.rs`,
//! `raw_token_quoted_option_20261120.rs`, `s6_tablec_characterize_20261120.rs`,
//! `inline_eval_mirror_closure.rs`. Those keep asserting the verdicts; this
//! file only asserts what they cannot: WHO decides.

use blastguard::model::Decision;
use blastguard::ruleengine::MIGRATED_FAMILIES;
use blastguard::shadow::compose_detect;
use std::fs;
use std::path::{Path, PathBuf};

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// 1. The engine has a fileops family and it is migrated.
#[test]
fn fileops_family_is_in_migrated_families() {
    let names: Vec<String> = MIGRATED_FAMILIES.iter().map(|f| format!("{f:?}")).collect();
    assert!(
        names.iter().any(|n| n == "Fileops"),
        "MIGRATED_FAMILIES must contain Family::Fileops; got {names:?}"
    );
}

/// `rules/fileops.toml` exists, is non-empty and declares deny rules for the
/// fileops tools.
#[test]
fn rules_fileops_toml_exists_with_deny_rule() {
    let p = crate_path("rules/fileops.toml");
    let text = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(!text.trim().is_empty(), "{p:?} is empty");
    for tool in ["mv", "chmod", "dd"] {
        assert!(
            text.contains(&format!("\"{tool}\"")),
            "no rule mentions tool {tool:?} in rules/fileops.toml"
        );
    }
    assert!(
        text.contains("decision = \"deny\""),
        "no deny rule in rules/fileops.toml"
    );
}

/// 2. Rows taken from existing tests that already assert Deny:
///    `mv /etc/hosts /tmp/hosts`, `unlink /etc/passwd`
///    (system_harm_bypass_round2_20261107.rs g2); `chmod -R 777 /usr`,
///    `dd if=/dev/zero of=/dev/disk0`, `truncate -s 0 /etc/passwd` (same file, g6);
///    `truncate -s 0 /usr/lib/libc.so` (s6_4_truncate_retire_20261120.rs).
///    With legacy faked to Allow the final decision must be Deny and the diff must
///    name a rule id defined in rules/fileops.toml: only the engine can supply that.
const DENY_ROWS: &[&str] = &[
    "mv /etc/hosts /tmp/hosts",
    "unlink /etc/passwd",
    "chmod -R 777 /usr",
    "dd if=/dev/zero of=/dev/disk0",
    "truncate -s 0 /usr/lib/libc.so",
];

#[test]
fn system_target_fileops_denied_by_engine_rule_with_id() {
    let toml = fs::read_to_string(crate_path("rules/fileops.toml"))
        .unwrap_or_else(|e| panic!("cannot read rules/fileops.toml: {e}"));
    assert!(!toml.trim().is_empty(), "rules/fileops.toml is empty");
    // re-anchored: C11 (3d40e7691) moved system-target attribution to
    // rules/system_harm_mark.toml (`harm-mark-system-target`); the id must still be
    // defined in one of the engine rule files.
    let mark = fs::read_to_string(crate_path("rules/system_harm_mark.toml"))
        .unwrap_or_else(|e| panic!("cannot read rules/system_harm_mark.toml: {e}"));
    assert!(
        !mark.trim().is_empty(),
        "rules/system_harm_mark.toml is empty"
    );
    let toml = format!("{toml}\n{mark}");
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
            "{cmd:?}: rule id {id:?} is not defined in rules/fileops.toml"
        );
    }
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read dir {dir:?}: {e}"));
    for ent in rd {
        let p = ent.unwrap().path();
        if p.is_dir() {
            rs_files(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// 3. The legacy top-level fileops judgment functions are gone (definition and
///    every call site, anywhere under src/). Path-class helpers (write_targets,
///    copy_split, ...) stay as fact producers and are NOT asserted. Never vacuous:
///    the scan must have read a non-trivial amount of source.
#[test]
fn legacy_fileops_judgment_functions_removed() {
    let mut files = Vec::new();
    rs_files(&crate_path("src"), &mut files);
    let mut total = 0usize;
    let mut offenders = Vec::new();
    for f in &files {
        let src = fs::read_to_string(f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
        total += src.len();
        for name in [
            "analyze_copy_move_expanded",
            "analyze_copy_move",
            "analyze_unlink_rmdir",
            "analyze_dd",
        ] {
            // identifier match followed by `(` or `,`/`}` import position; a
            // doc mention in prose is not a call, so require `name(` or an
            // import-list entry `name,`.
            if src.contains(&format!("{name}(")) || src.contains(&format!("{name},")) {
                offenders.push(format!("{} still references {name}", f.display()));
            }
        }
    }
    assert!(
        total > 100_000,
        "src scan read only {total} bytes (vacuous)"
    );
    assert!(offenders.is_empty(), "legacy fns remain: {offenders:#?}");
}

/// 3b. The inline judgment arms in command_at.rs (chmod / truncate / chown) are
/// gone: those verbs are no longer decided by hand-written dispatch arms.
#[test]
fn legacy_inline_fileops_arms_removed() {
    let p = crate_path("src/detect/command_at.rs");
    let src = fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}"));
    assert!(!src.trim().is_empty(), "{p:?} is empty (vacuous)");
    for arm in [
        "\"chmod\" =>",
        "\"truncate\" =>",
        "verb @ (\"chown\" | \"chgrp\") =>",
    ] {
        assert!(
            !src.contains(arm),
            "command_at.rs still has legacy inline arm {arm}"
        );
    }
}
