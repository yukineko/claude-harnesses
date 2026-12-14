//! fde-t23 R4: docs and comments match the real behavior (push.toml is model-writable;
//! push-human.toml and push-grants are model-protected). Text assertions only.
//! Absence of a phrase is necessary, not sufficient (a reworded claim is not detected).

// Whole-file integration test: unwrap/expect/panic are intentional asserts here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    let p = root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// Paragraphs are separated by blank lines (whitespace-only lines count as blank).
fn paragraphs(doc: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Vec<&str> = Vec::new();
    for l in doc.lines() {
        if l.trim().is_empty() {
            if !cur.is_empty() {
                out.push(cur.join("\n"));
                cur.clear();
            }
        } else {
            cur.push(l);
        }
    }
    if !cur.is_empty() {
        out.push(cur.join("\n"));
    }
    out
}

fn assert_cooccur(rel: &str, needles: &[&str]) {
    let d = read(rel);
    let ok = paragraphs(&d)
        .iter()
        .any(|p| needles.iter().all(|n| p.contains(n)));
    assert!(
        ok,
        "{rel}: no single paragraph (blank-line separated) contains all of {needles:?}"
    );
}

const STALE: [&str; 4] = [
    "モデルは push.toml も",
    "人間の 1 回限りの設定",
    "人間が一度だけ作り",
    "push.toml cannot be shown to be untouched",
];

fn assert_no_stale(rel: &str) {
    let d = read(rel);
    for s in STALE {
        assert!(!d.contains(s), "{rel} still contains stale phrase `{s}`");
    }
}

#[test]
fn r4_no_stale_phrase_readme() {
    assert_no_stale("crates/fde/README.ja.md");
}

#[test]
fn r4_no_stale_phrase_skill() {
    assert_no_stale("crates/fde/skills/fde/SKILL.md");
}

#[test]
fn r4_no_stale_phrase_push_grant_spec() {
    assert_no_stale("docs/specs/push-grant.md");
}

#[test]
fn r4_no_stale_phrase_design_doc() {
    assert_no_stale("docs/DESIGN-fde-autonomous-run.md");
}

#[test]
fn r4_no_stale_phrase_gate_rs() {
    assert_no_stale("crates/fde/src/gate.rs");
}

#[test]
fn r4_no_stale_phrase_push_delegate_rs() {
    assert_no_stale("crates/fde/src/push_delegate.rs");
}

#[test]
fn r4_readme_push_human_toml_how_to() {
    assert_cooccur(
        "crates/fde/README.ja.md",
        &["push-human.toml", "push = \"human\""],
    );
}

#[test]
fn r4_skill_push_human_toml_how_to() {
    assert_cooccur(
        "crates/fde/skills/fde/SKILL.md",
        &["push-human.toml", "push = \"human\""],
    );
}

#[test]
fn r4_readme_push_toml_model_writable_and_protected_areas() {
    assert_cooccur(
        "crates/fde/README.ja.md",
        &["push.toml", "push-human.toml", "push-grants"],
    );
}

#[test]
fn r4_skill_push_toml_model_writable_and_protected_areas() {
    assert_cooccur(
        "crates/fde/skills/fde/SKILL.md",
        &["push.toml", "push-human.toml", "push-grants"],
    );
}

#[test]
fn r4_rulings_records_2026_12_14_push_toml() {
    assert_cooccur("docs/rulings.md", &["2026-12-14", "push.toml"]);
}
