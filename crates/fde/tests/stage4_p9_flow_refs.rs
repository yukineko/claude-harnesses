// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage-4 piece 9 (docs/DESIGN-fde-stage4-sources.md piece 9, D-6, D-11): the
//! source plugins' skills (scout / compass / backlog / hypothesis) must not send
//! the reader to `/flow`; each place points to `/fde:loop`. The only allowed
//! `/flow` mention is a line that says `/flow` is a shim pointing to `/fde:loop`.
//! Lives in the fde crate because scout has no crate of its own.
//!
//! Scanned: every `*.md` under crates/{scout,compass,backlog,hypothesis}/skills.
//! (crates/flow itself and docs history are out of scope: not scanned.)
//!
//! NOT proven: that scout can actually launch `/fde:loop` (prompt-submit's block
//! is fde's own tests), or the wording quality.

use std::fs;
use std::path::{Path, PathBuf};

const CRATES: [&str; 4] = ["scout", "compass", "backlog", "hypothesis"];

fn repo_crates() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn md_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd =
        fs::read_dir(dir).unwrap_or_else(|e| panic!("{} must be readable: {e}", dir.display()));
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            md_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

fn all_skill_files() -> Vec<PathBuf> {
    let mut v = Vec::new();
    for c in CRATES {
        md_files(&repo_crates().join(c).join("skills"), &mut v);
    }
    v.sort();
    v
}

/// True if the line mentions the `/flow` skill (not `/flowchart`, `/flow-watch`...).
fn mentions_flow(line: &str) -> bool {
    let mut rest = line;
    while let Some(i) = rest.find("/flow") {
        let after = &rest[i + "/flow".len()..];
        let next = after.chars().next();
        if !next.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == ':') {
            return true;
        }
        rest = after;
    }
    false
}

/// An allowed mention: the line itself says `/flow` is a shim and points to `/fde:loop`.
fn is_shim_pointer(line: &str) -> bool {
    line.contains("shim") && line.contains("/fde:loop")
}

#[test]
fn scan_covers_the_source_skills() {
    // Not RED: guards the RED test below against passing vacuously.
    let files = all_skill_files();
    assert!(
        files.len() >= 4,
        "expected scout/compass/backlog/hypothesis skill files, found {files:?}"
    );
    assert!(
        files
            .iter()
            .any(|p| p.ends_with("scout/skills/scout/SKILL.md")),
        "scout skill must be scanned: {files:?}"
    );
}

#[test]
#[ignore = "RED: stage-4 p9 17 `/flow` references remain in scout(13)/backlog(3)/compass(1) skills"]
fn no_flow_reference_remains_except_a_shim_pointer() {
    let mut bad = Vec::new();
    for p in all_skill_files() {
        let text = fs::read_to_string(&p).unwrap();
        for (i, l) in text.lines().enumerate() {
            if mentions_flow(l) && !is_shim_pointer(l) {
                bad.push(format!("{}:{}: {}", p.display(), i + 1, l.trim()));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} `/flow` reference(s) must point to /fde:loop:\n{}",
        bad.len(),
        bad.join("\n")
    );
}

#[test]
#[ignore = "RED: stage-4 p9 scout/backlog/compass skills do not point to /fde:loop yet"]
fn each_former_flow_place_points_to_fde_loop() {
    for rel in [
        "scout/skills/scout/SKILL.md",
        "backlog/skills/backlog/SKILL.md",
        "compass/skills/compass/SKILL.md",
    ] {
        let text = fs::read_to_string(repo_crates().join(rel)).unwrap();
        assert!(
            text.contains("/fde:loop"),
            "{rel} must point to `/fde:loop`"
        );
    }
}

#[test]
#[ignore = "RED: stage-4 p9 scout skill has no bypassPermissions branch for the autonomy auto-launch"]
fn scout_autolaunch_is_gated_on_bypass_permissions_else_proposal() {
    let text = fs::read_to_string(repo_crates().join("scout/skills/scout/SKILL.md")).unwrap();
    // D-6: /fde:loop needs bypassPermissions (stage 3 D-4); otherwise fall to a proposal.
    assert!(
        text.contains("bypassPermissions"),
        "scout skill must name the bypassPermissions condition for auto-launching /fde:loop"
    );
    assert!(
        text.contains("/fde:loop"),
        "scout skill must launch/propose /fde:loop"
    );
}
