#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c10-destructive-device, 2026-12-03): catalog family C10
//! DestructiveDevice (device destruction, fork bomb, `shred`) must be decided by
//! declarative rules through the rule engine (`rules/destructive_device.toml`),
//! not by the hand-written sites: the fork-bomb signature in
//! `src/detect.rs` (`detect_bash_rules`, "fork bomb pattern detected"), the
//! `shred` / `mkfs*` arms in `src/detect/command_at.rs`, and the table
//! `irreversible_device_verb` in `src/detect/interpreter.rs`.
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - `Family::DestructiveDevice`, listed in `ruleengine::MIGRATED_FAMILIES`,
//!   rules in `rules/destructive_device.toml`, facts `tool = "device"`.
//! - Rule ids (each an `id = "..."` line in some `rules/*.toml`):
//!   Deny: `device-fork-bomb`, `device-mkfs` (mkfs*), `device-format`
//!   (mke2fs/mkswap/mkntfs/mkdosfs), `device-wipefs`, `device-blkdiscard`,
//!   `device-sgdisk-zap`, `device-disk-label` (parted/sfdisk/cfdisk/fdisk
//!   mklabel), `device-nvme-format`, `device-cryptsetup-erase`,
//!   `device-lvm-remove`, `device-hdparm-erase`, `device-badblocks-write`,
//!   `device-crontab-remove`, `device-chattr-immutable`, `device-shred`.
//!   Ask: `device-shred-confined` (shred whose targets are confined to a safe root).
//!   User ruling 2026-12-03: a shred of a SYSTEM target (e.g. `/etc/shadow`) is marked
//!   and attributed to `harm-mark-system-target` by the C11 contract
//!   (`system_harm_mark_rules_migrated_red_20261203.rs`), which owns that attribution;
//!   this file therefore proves `device-shred` with a non-system relative target.
//!
//! Parity oracle (existing tests, NOT duplicated; they keep asserting the
//! verdicts and must stay green through the migration):
//! `src/detect/tests.rs` (`denies_truncate_shred_mkfs_dd_chmod_chown_find`,
//! `denies_truncating_redirect_and_fork_bomb`, the `shred --help` family),
//! `scoped_destructive.rs` (confined `shred` Ask + hardened Deny + protected
//! targets), `high_blast_tier.rs`, `env_exec_vars_675eb991.rs`,
//! `inline_eval_mirror_closure.rs`, `b2_function_heredoc_adversarial_20261120.rs`,
//! `heredoc_quoted_body_redirect_false_positive.rs`.
//! This file only asserts what they cannot: WHO decides.
//!
//! DOES NOT PROVE: the Deny/Ask reason text; that wrapper nesting (`bash -c`,
//! `env`, heredoc, subagent context) still denies after migration (the oracles
//! do); that facts extraction is complete for forms not listed in `DENY_ROWS`
//! (e.g. `vgremove`/`pvremove`, `sfdisk`/`cfdisk`/`fdisk mklabel`, other `mkfs.*`,
//! `cryptsetup erase`, whitespace-varied fork bombs); that
//! `device-shred-confined` is the rule that decided the confined Ask at runtime
//! (the shadow diff is only emitted when legacy and engine differ, and
//! `compose_detect` takes no `SafeRoots`; this file proves only that the rule is
//! defined as Ask and that the legacy shred site is gone); Undetermined
//! handling (unparseable input); that the controls stay Allow under every scope.

use blastguard::detect::{self, detect};
use blastguard::model::Decision;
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

/// The `decision = "..."` of the rule block that defines `id` (None if the id
/// or its decision line is missing).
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

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// (command, expected rule id). Each row is Deny today via the legacy sites.
/// Static literals only (no `$` expansion, which shellexp would deny first).
const DENY_ROWS: &[(&str, &str)] = &[
    (":(){ :|:& };:", "device-fork-bomb"),
    ("mkfs.ext4 /dev/sdb1", "device-mkfs"),
    ("mkswap /dev/sdb2", "device-format"),
    ("wipefs -a /dev/sdb", "device-wipefs"),
    ("blkdiscard /dev/sdb", "device-blkdiscard"),
    ("sgdisk --zap-all /dev/sdb", "device-sgdisk-zap"),
    ("parted /dev/sdb mklabel gpt", "device-disk-label"),
    ("nvme format /dev/nvme0n1", "device-nvme-format"),
    ("cryptsetup luksErase /dev/sdb1", "device-cryptsetup-erase"),
    ("lvremove vg0/lv0", "device-lvm-remove"),
    (
        "hdparm --security-erase NULL /dev/sdb",
        "device-hdparm-erase",
    ),
    ("badblocks -w /dev/sdb", "device-badblocks-write"),
    ("crontab -r", "device-crontab-remove"),
    ("chattr +i /etc/hosts", "device-chattr-immutable"),
    ("shred notes.txt", "device-shred"),
];

const ALL_IDS: &[&str] = &[
    "device-fork-bomb",
    "device-mkfs",
    "device-format",
    "device-wipefs",
    "device-blkdiscard",
    "device-sgdisk-zap",
    "device-disk-label",
    "device-nvme-format",
    "device-cryptsetup-erase",
    "device-lvm-remove",
    "device-hdparm-erase",
    "device-badblocks-write",
    "device-crontab-remove",
    "device-chattr-immutable",
    "device-shred",
    "device-shred-confined",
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

const CONFINED_CMD: &str = "shred target/secret.bin";

/// Sanity (not RED): every `DENY_ROWS` input is Deny through the real `detect`
/// today, so the RED tests below fail for WHO-decides, not for a mistyped input.
#[test]
fn deny_rows_are_deny_through_detect() {
    let mut bad = Vec::new();
    for (cmd, _) in DENY_ROWS {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if !matches!(d, Decision::Deny(_)) {
            bad.push(format!("{cmd:?}: {d:?}"));
        }
    }
    assert!(bad.is_empty(), "inputs not Deny through detect: {bad:#?}");
}

/// Sanity (not RED): a shred confined to a safe root is an Ask today (and
/// hardens to Deny with no human present).
#[test]
fn confined_shred_is_ask_through_detect_scoped() {
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": CONFINED_CMD })), &roots());
    assert!(d.is_ask(), "{CONFINED_CMD:?} must Ask today; got {d:?}");
    assert!(
        d.clone().hardened().is_deny(),
        "must harden to Deny; got {d:?}"
    );
}

/// Controls: near-miss forms that are Allow today and must stay Allow, through
/// `detect` and the engine composition (an over-broad rule would flip them).
#[test]
fn near_miss_controls_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "crontab -l",
        "chattr -i x",
        // `parted -l` removed: user ruling 2026-12-08 denies the whole word (fdisk / parted ...,
        // including read-only -l); see tests/disk_destroy_denylist_20261208.rs.
        "nvme list",
        "shred --help",
        "echo hello",
        "ls /tmp",
    ] {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        if d != Decision::Allow || fin != Decision::Allow {
            bad.push(format!("{cmd:?}: detect={d:?} compose={fin:?}"));
        }
    }
    assert!(bad.is_empty(), "controls not Allow: {bad:#?}");
}

/// `Family::DestructiveDevice` is migrated and its rule file exists with
/// `tool = "device"` facts.
#[test]
fn destructive_device_family_is_migrated_with_rule_file() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    assert!(
        fams.contains("DestructiveDevice"),
        "Family::DestructiveDevice is not in MIGRATED_FAMILIES: {fams}"
    );
    let f = crate_path("rules/destructive_device.toml");
    assert!(f.is_file(), "rules/destructive_device.toml does not exist");
    let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
    assert!(
        text.contains("tool = \"device\""),
        "rules/destructive_device.toml has no `tool = \"device\"` match"
    );
}

/// Every fixed id is defined with the right decision (all Deny except
/// `device-shred-confined`, which is Ask).
#[test]
fn every_device_rule_id_defined_with_right_decision() {
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for id in ALL_IDS {
        let want = if *id == "device-shred-confined" {
            "ask"
        } else {
            "deny"
        };
        if !defines_id(&toml, id) {
            bad.push(format!("{id}: not defined in any rules/*.toml"));
        } else if decision_of(&toml, id).as_deref() != Some(want) {
            bad.push(format!("{id}: decision is not {want:?}"));
        }
    }
    assert!(bad.is_empty(), "rule problems: {bad:#?}");
}

/// For each representative input, when legacy says Allow the engine alone must
/// still Deny, attributed to the fixed rule id: only the engine can supply that.
#[test]
fn each_device_form_denied_by_engine_rule_with_fixed_id() {
    let toml = all_rules_text();
    for (cmd, want_id) in DENY_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)),
            "{cmd:?}: engine must Deny when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        assert!(
            matches!(diff.engine, Outcome::Covered(Decision::Deny(_))),
            "{cmd:?}: engine outcome must be Covered(Deny); got {:?}",
            diff.engine
        );
        assert_eq!(
            diff.rule_id.as_deref(),
            Some(*want_id),
            "{cmd:?}: wrong rule id"
        );
        assert!(
            defines_id(&toml, want_id),
            "{cmd:?}: rule id {want_id:?} is not defined in any rules/*.toml"
        );
    }
}

/// The legacy C10 sites no longer construct the Decision.
#[test]
fn legacy_device_deny_sites_removed() {
    let det = read_src("src/detect.rs");
    assert!(
        !det.contains("fork bomb pattern detected"),
        "src/detect.rs still constructs the fork-bomb Deny"
    );
    let cmd_at = read_src("src/detect/command_at.rs");
    for needle in [
        "shred destroys file contents irreversibly",
        "mkfs formats a filesystem, destroying all data",
        "irreversible_device_verb",
    ] {
        assert!(
            !cmd_at.contains(needle),
            "src/detect/command_at.rs still contains {needle:?}"
        );
    }
    let interp = read_src("src/detect/interpreter.rs");
    assert!(
        !interp.contains("fn irreversible_device_verb"),
        "src/detect/interpreter.rs still defines irreversible_device_verb"
    );
}
