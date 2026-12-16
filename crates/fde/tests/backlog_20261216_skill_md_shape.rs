// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! DoD-C1 run-log (2026-12-16) S1 and S3/S4 repros about the SKILL.md. Run:
//! `cargo test -p fde --test backlog_20261216_skill_md_shape -- --ignored`.
//!
//! S1: a 68KB single SKILL.md cannot be read whole (the Read tool elides the
//! middle), so a "follow every line" rule cannot be followed.
//! S3/S4: with no `webqa` in the environment, the skill gives no standard form
//! for a web requirement's substitute CMD and cannot express a rendered
//! measurement (e.g. scrollWidth at 360px) as unmeasured.

use std::fs;
use std::path::PathBuf;

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/fde/SKILL.md");
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// Ceiling chosen so one Read call can return the whole file (the observed
/// elision starts well below 68KB); the figure is a repro threshold, not a
/// design value.
const MAX_SKILL_BYTES: usize = 40_000;

#[test]
#[ignore = "RED(backlog:S1): SKILL.md is 68KB and Read elides its middle"]
fn skill_md_fits_one_read() {
    let n = skill().len();
    assert!(
        n <= MAX_SKILL_BYTES,
        "SKILL.md is {n} bytes (> {MAX_SKILL_BYTES}); a single Read elides the middle"
    );
}

#[test]
#[ignore = "RED(backlog:S3/S4): no standard substitute CMD / unmeasured form for web without webqa"]
fn skill_md_has_web_without_webqa_form() {
    let s = skill();
    let has_absent = [
        "webqa が無い",
        "webqa が使えない",
        "webqa 不在",
        "webqa が入っていない",
    ]
    .iter()
    .any(|p| s.contains(p));
    assert!(
        has_absent,
        "SKILL.md never says what a web requirement's CMD is when webqa is absent"
    );
    assert!(
        s.contains("未計測"),
        "SKILL.md has no form for a rendered measurement that cannot be taken (未計測)"
    );
}
