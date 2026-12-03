#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c11-system-harm-mark, 2026-12-03): catalog family C11 SystemHarmMark
//! (the post-hoc system-harm mark on a shape Deny) must be decided by declarative
//! rules through the rule engine (`rules/system_harm_mark.toml`), not by the
//! hand-written sites: `mark_system_harm` in `src/detect/harm_mark.rs`
//! (turns a plain Deny into `Decision::deny_system_harm` with the same reason
//! when a target is the system or the home dir itself) and the budget-exhausted
//! branch of `shallow_visit` in `src/detect/budget.rs` (a possible system-harm
//! candidate that can no longer be judged -> marked Deny).
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - `Family::SystemHarmMark`, listed in `ruleengine::MIGRATED_FAMILIES`,
//!   rules in `rules/system_harm_mark.toml`, facts `tool = "harm"`.
//! - Rule ids (each an `id = "..."` line in some `rules/*.toml`, both `deny`):
//!   `harm-mark-system-target` (a shape Deny whose target is the system or the
//!   home dir itself; its reason carries `SYSTEM_HARM_MARK`, the shape rule's
//!   reason otherwise unchanged) and `harm-budget-exhausted` (budget exhausted
//!   at a possible system-harm position; its reason carries `SYSTEM_HARM_MARK`).
//!
//! Parity oracle (existing tests, NOT duplicated; they keep asserting the
//! verdicts and must stay green through the migration):
//! `src/detect/tests.rs` (`denies_truncate_shred_mkfs_dd_chmod_chown_find`,
//! `d4_exponential_find_exec_is_bounded_and_denies`), `scoped_destructive.rs`
//! (repeat-stays-Deny for marked targets, confined Ask), `depth_limit_fail_open.rs`
//! (budget-bound inputs), `high_blast_tier.rs`.
//! This file only asserts what they cannot: WHO decides.
//!
//! DOES NOT PROVE:
//! - Attribution of the BUDGET mark. `harm-budget-exhausted` fires from the
//!   thread-local visit counter of `shallow_visit`, which is not a fact the
//!   public API can feed (`compose_detect` takes a command string only), and no
//!   existing test drives `priority >= MAX_PRIORITY_SHALLOW_VISITS` on a
//!   candidate (grep "may reach a system directory" hits only budget.rs). So
//!   this file pins only that the rule id is defined as a marked deny and that
//!   `budget.rs` no longer constructs `deny_system_harm`. Whether the engine
//!   really emits it on exhaustion is NOT proven; an implementer-side test that
//!   needs a budget fact API must be reported, not guessed.
//! - HOME-directory marking through the engine. The home dir is only placed
//!   when a scope is known (`detect_scoped`); `compose_detect` is unscoped, and
//!   on the scoped path the shadow diff carries `rule_id = None` today (probed
//!   2026-12-03), so the home half of `harm-mark-system-target` has no
//!   observable rule id here. Only `/etc`-style system targets are attributed.
//! - That `harm-mark-system-target` wins over the shape rule's own id
//!   (`device-shred`, `fileops-dd-of-write`, `fileops-truncate-unconfined`) when
//!   both match: the RED rows assert the mark's id, which encodes that
//!   precedence choice from the fixed contract.
//! - The Deny reason text beyond containing the mark; wrapper nesting (the
//!   oracles do); forms not listed (`rm -rf ~` is a plain Deny TODAY even
//!   scoped, see below: it is neither asserted marked nor unmarked here).
//!
//! Observed 2026-12-03 (`is_system_harm()`, via `detect` unscoped; `scoped` =
//! `detect_scoped` with project=/home/yuki/proj, home=/home/yuki):
//! `find /etc -delete` true; `rm -rf /etc` true; `rm -rf /` true; `chmod -R 777
//! /usr` true; `chown -R root /etc` true; `truncate -s 0 /etc/hosts` true;
//! `shred /etc/passwd` true; `dd if=/dev/zero of=/etc/hosts` true; `rm -rf ~`
//! false (also false scoped: contradicts the module doc's "rm -rf ~" example);
//! `find ~ -delete`, `chmod -R 777 ~` false (also scoped); `find /home/yuki
//! -delete` false unscoped, true scoped. Non-system `/tmp/x` targets: false.
//! Through the engine alone (`compose_detect(cmd, Allow)`): `find /etc -delete`
//! (`find-delete-system-harm`), `rm -rf /etc` (`rm-system-harm`), `chmod -R 777
//! /usr` / `chown -R root /etc` (`fileops-system-harm`) are ALREADY marked;
//! `truncate`/`shred`/`dd` on /etc are Deny but NOT marked (the post-hoc mark
//! is legacy-only): that gap is what the RED rows pin.

use blastguard::detect::{self, detect};
use blastguard::model::{Decision, SYSTEM_HARM_MARK};
use blastguard::ruleengine::{Outcome, MIGRATED_FAMILIES};
use blastguard::scope::SafeRoots;
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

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
    text
}

fn id_line_value(l: &str) -> Option<String> {
    let r = l
        .trim()
        .strip_prefix("id")?
        .trim_start()
        .strip_prefix('=')?;
    Some(r.trim().trim_matches('"').to_string())
}

fn defines_id(toml: &str, id: &str) -> bool {
    toml.lines()
        .any(|l| id_line_value(l).as_deref() == Some(id))
}

/// The lines of the `[[rule]]` block that defines `id` (empty if undefined).
fn block_of(toml: &str, id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_block = false;
    for l in toml.lines() {
        if l.trim() == "[[rule]]" {
            if in_block {
                break;
            }
            out.clear();
        }
        out.push(l.to_string());
        if id_line_value(l).as_deref() == Some(id) {
            in_block = true;
        }
    }
    if in_block {
        out
    } else {
        Vec::new()
    }
}

fn field_of(block: &[String], key: &str) -> Option<String> {
    block.iter().find_map(|l| {
        let r = l.trim().strip_prefix(key)?.trim_start().strip_prefix('=')?;
        Some(r.trim().trim_matches('"').to_string())
    })
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

const MARK_ID: &str = "harm-mark-system-target";
const BUDGET_ID: &str = "harm-budget-exhausted";

/// Shape Denies on a SYSTEM target that the legacy post-hoc mark turns into a
/// marked Deny today but the engine alone does NOT mark (probed 2026-12-03).
/// Static literals only (no `$` expansion, which shellexp would deny first).
const ENGINE_UNMARKED_ROWS: &[&str] = &[
    "truncate -s 0 /etc/hosts",
    "shred /etc/passwd",
    "dd if=/dev/zero of=/etc/hosts",
];

/// Marked by the legacy path AND already by the engine through the shape
/// rule's own mark (`*-system-harm` ids), so they stay marked either way.
const ENGINE_ALREADY_MARKED_ROWS: &[&str] = &[
    "find /etc -delete",
    "rm -rf /etc",
    "chmod -R 777 /usr",
    "chown -R root /etc",
];

/// The same shapes on a non-system target: a plain (unmarked) Deny.
const NON_SYSTEM_DENY_ROWS: &[&str] = &[
    "truncate -s 0 /tmp/x",
    "shred /tmp/x",
    "dd if=/dev/zero of=/tmp/x count=1",
    "rm -rf /tmp/x",
    "chmod -R 777 /tmp/x",
    "find /tmp/x -delete",
];

const PROJECT: &str = "/home/yuki/proj";
const HOME: &str = "/home/yuki";

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn roots() -> SafeRoots {
    SafeRoots::new(
        Some(PROJECT),
        Some(PROJECT),
        Some(HOME),
        None,
        Some(identity),
    )
}

fn det(cmd: &str) -> Decision {
    detect("Bash", Some(&json!({ "command": cmd })))
}

// ---------------------------------------------------------------------------
// Sanity / controls (NOT RED): the marking behaviour itself, as it is today.
// ---------------------------------------------------------------------------

/// A shape Deny on a system target is a MARKED Deny through the real `detect`.
#[test]
fn system_target_shape_deny_is_marked_today() {
    let mut bad = Vec::new();
    for cmd in ENGINE_UNMARKED_ROWS
        .iter()
        .chain(ENGINE_ALREADY_MARKED_ROWS)
    {
        let d = det(cmd);
        if !(matches!(d, Decision::Deny(_)) && d.is_system_harm()) {
            bad.push(format!("{cmd:?}: {d:?}"));
        }
    }
    assert!(bad.is_empty(), "not a marked Deny through detect: {bad:#?}");
}

/// The same shapes on a non-system target are a plain Deny: NOT marked, so the
/// repeat downgrade they had before keeps applying.
#[test]
fn non_system_target_shape_deny_is_unmarked_today() {
    let mut bad = Vec::new();
    for cmd in NON_SYSTEM_DENY_ROWS {
        let d = det(cmd);
        if !(matches!(d, Decision::Deny(_)) && !d.is_system_harm()) {
            bad.push(format!("{cmd:?}: {d:?}"));
        }
    }
    assert!(bad.is_empty(), "not a plain unmarked Deny: {bad:#?}");
}

/// Allow and Ask pass through the mark untouched (never marked, never harder).
#[test]
fn allow_and_ask_pass_through_unmarked() {
    for cmd in ["ls /etc", "echo hi", "cat /etc/hostname"] {
        let d = det(cmd);
        assert!(
            matches!(d, Decision::Allow),
            "{cmd:?} must stay Allow; got {d:?}"
        );
    }
    // Confined shred / rm under the project root: Ask, not marked.
    for cmd in ["shred target/secret.bin", "rm -rf /home/yuki/proj/target"] {
        let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots());
        assert!(
            matches!(d, Decision::Ask(_)) && !d.is_system_harm(),
            "{cmd:?} must be an unmarked Ask; got {d:?}"
        );
    }
    // dd to a temp file under the scope: Allow.
    let d = detect::detect_scoped(
        "Bash",
        Some(&json!({ "command": "dd if=/dev/zero of=/tmp/x" })),
        &roots(),
    );
    assert!(matches!(d, Decision::Allow), "got {d:?}");
}

/// The shapes the engine already marks keep being marked by the engine alone
/// (legacy verdict Allow), so the migration must not lose them.
#[test]
fn engine_already_marks_shape_rule_system_targets() {
    let mut bad = Vec::new();
    for cmd in ENGINE_ALREADY_MARKED_ROWS {
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        if !(matches!(fin, Decision::Deny(_)) && fin.is_system_harm()) {
            bad.push(format!("{cmd:?}: {fin:?}"));
        }
    }
    assert!(bad.is_empty(), "engine no longer marks: {bad:#?}");
}

/// Pins the gap itself: today the engine alone Denies these WITHOUT the mark
/// (the mark exists only in the legacy post-hoc path). When this control starts
/// failing, the RED test below is what turned green; delete this control then.
#[test]
fn engine_alone_denies_but_does_not_mark_truncate_shred_dd_today() {
    for cmd in ENGINE_UNMARKED_ROWS {
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        assert!(matches!(fin, Decision::Deny(_)), "{cmd:?}: {fin:?}");
        assert!(
            !fin.is_system_harm(),
            "{cmd:?}: engine already marks it; the C11 RED row is now satisfied: {fin:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// RED: WHO decides.
// ---------------------------------------------------------------------------

#[test]
#[ignore = "RED until C11 migration (mig-c11-system-harm-mark): Family::SystemHarmMark + rules/system_harm_mark.toml"]
fn system_harm_mark_family_migrated() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    assert!(
        fams.contains("SystemHarmMark"),
        "Family::SystemHarmMark is not in MIGRATED_FAMILIES: {fams}"
    );
    let f = crate_path("rules/system_harm_mark.toml");
    assert!(f.is_file(), "rules/system_harm_mark.toml does not exist");
    let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
    assert!(
        text.contains("tool = \"harm\""),
        "rules/system_harm_mark.toml has no `tool = \"harm\"` match"
    );
}

/// Both fixed ids are defined as `deny`, and their reason carries the mark.
#[test]
#[ignore = "RED until C11 migration (mig-c11-system-harm-mark): rule ids not yet defined"]
fn harm_rule_ids_defined_as_marked_deny() {
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for id in [MARK_ID, BUDGET_ID] {
        let blk = block_of(&toml, id);
        if blk.is_empty() {
            bad.push(format!("{id}: not defined"));
            continue;
        }
        let dec = field_of(&blk, "decision");
        if dec.as_deref() != Some("deny") {
            bad.push(format!("{id}: decision {dec:?}, want \"deny\""));
        }
        let reason = field_of(&blk, "reason").unwrap_or_default();
        if !reason.contains(SYSTEM_HARM_MARK) {
            bad.push(format!("{id}: reason lacks SYSTEM_HARM_MARK: {reason:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The mark on a system target is attributed to the engine under the fixed id:
/// legacy Allow + engine alone -> marked Deny with `harm-mark-system-target`.
#[test]
#[ignore = "RED until C11 migration (mig-c11-system-harm-mark): engine does not mark truncate/shred/dd system targets"]
fn system_target_mark_is_attributed_to_engine_rule() {
    let toml = all_rules_text();
    for cmd in ENGINE_UNMARKED_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)) && fin.is_system_harm(),
            "{cmd:?}: engine must produce a marked Deny; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        assert!(
            matches!(&diff.engine, Outcome::Covered(d @ Decision::Deny(_)) if d.is_system_harm()),
            "{cmd:?}: engine outcome must be Covered(marked Deny); got {:?}",
            diff.engine
        );
        assert_eq!(
            diff.rule_id.as_deref(),
            Some(MARK_ID),
            "{cmd:?}: wrong rule id"
        );
        assert!(defines_id(&toml, MARK_ID), "{MARK_ID} not defined in rules");
    }
}

/// The legacy C11 sites no longer construct the marked Deny.
#[test]
#[ignore = "RED until C11 migration (mig-c11-system-harm-mark): legacy mark sites still present"]
fn legacy_harm_mark_sites_removed() {
    for rel in ["src/detect/harm_mark.rs", "src/detect/budget.rs"] {
        let src = read_src(rel);
        assert!(
            !src.contains("deny_system_harm("),
            "{rel} still constructs Decision::deny_system_harm(..)"
        );
    }
}
