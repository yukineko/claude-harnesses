// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R6 of spec fde-multisession: the feature is documented in README.ja.md,
//! skills/fde/SKILL.md and docs/DESIGN-fde-autonomous-run.md (fde-parallel).
//! Run: `cargo test -p fde --test multisession_docs`.
//!
//! This proves PRESENCE of fixed marker strings only, not that the prose is
//! true; truth is carried by the behavioural tests of R1-R5.
//!
//! Fixed Japanese markers (chosen here, the implementer writes the prose to
//! contain them): holder-only `保持者のみ`, owner `所有者`, legacy-unowned
//! `unowned (legacy`, barrier `セッション横断バリア`.

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

const ENGLISH: [&str; 6] = [
    "fde run claim",
    "--release --force",
    "fde run handover",
    "CLAUDE_CODE_SESSION_ID",
    "owner.json",
    "cmd-runs",
];

const JAPANESE: [(&str, &str); 4] = [
    ("holder-only", "保持者のみ"),
    ("owner", "所有者"),
    ("legacy-unowned", "unowned (legacy"),
    ("barrier", "セッション横断バリア"),
];

fn assert_markers(what: &str, text: &str) {
    let mut missing: Vec<String> = Vec::new();
    for m in ENGLISH {
        if !text.contains(m) {
            missing.push(format!("`{m}`"));
        }
    }
    for (name, m) in JAPANESE {
        if !text.contains(m) {
            missing.push(format!("{name} marker `{m}`"));
        }
    }
    assert!(
        missing.is_empty(),
        "{what} lacks multi-session markers: {}",
        missing.join(", ")
    );
}

#[test]
fn readme_documents_the_multisession_commands_and_rules() {
    assert_markers("crates/fde/README.ja.md", &read("README.ja.md"));
}

#[test]
fn skill_documents_the_multisession_commands_and_rules() {
    assert_markers(
        "crates/fde/skills/fde/SKILL.md",
        &read("skills/fde/SKILL.md"),
    );
}

#[test]
fn design_fde_parallel_section_mentions_claim() {
    let doc = read("../../docs/DESIGN-fde-autonomous-run.md");
    let start = doc
        .find("## 並列実行(fde-parallel")
        .expect("the fde-parallel section exists in the DESIGN doc");
    let rest = &doc[start + 3..];
    let end = rest.find("\n## ").unwrap_or(rest.len());
    let section = &rest[..end];
    assert!(
        section.contains("claim"),
        "the fde-parallel section of DESIGN-fde-autonomous-run.md must carry the multi-session `claim` item"
    );
}
