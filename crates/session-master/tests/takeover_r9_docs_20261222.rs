#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `session-master takeover`, R9 of docs/specs/session-master-takeover.md:
//! README.ja.md and SKILL.md document the usage and the refusal conditions.
//!
//! DOES NOT PROVE: that the wording is correct or complete. It only checks that
//! the usage appears and that, within +-800 chars of some "takeover" mention,
//! each refusal condition has a term.

use std::path::PathBuf;

const WINDOW: usize = 800;
const README: &str = "README.ja.md";
const SKILL: &str = "skills/session-master/SKILL.md";

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn windows(text: &str, anchor: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    text.match_indices(anchor)
        .map(|(b, _)| {
            let at = text[..b].chars().count();
            let from = at.saturating_sub(WINDOW);
            let to = (at + WINDOW).min(chars.len());
            chars[from..to].iter().collect()
        })
        .collect()
}

fn assert_documented(rel: &str) {
    let t = read(rel);
    assert!(
        t.contains("session-master takeover --reason"),
        "{rel}: usage `session-master takeover --reason` missing"
    );
    let groups: [&[&str]; 3] = [
        &["--reason"],
        &["in_progress"],
        &["drain", "background push", "バックグラウンド"],
    ];
    let ok = windows(&t, "takeover")
        .iter()
        .any(|w| groups.iter().all(|g| g.iter().any(|x| w.contains(x))));
    assert!(
        ok,
        "{rel}: no text around `takeover` covers all refusal conditions {groups:?}"
    );
}

#[test]
fn r9_readme_documents_takeover() {
    assert_documented(README);
}

#[test]
fn r9_skill_documents_takeover() {
    assert_documented(SKILL);
}

#[test]
fn r9_skill_member_procedure_tells_when_to_take_over() {
    let t = read(SKILL);
    let start = t.find("## member の手順").expect("member section");
    let rest = &t[start + 3..];
    let section = &rest[..rest.find("\n## ").unwrap_or(rest.len())];
    assert!(
        section.contains("session-master takeover --reason"),
        "member section lacks the takeover step: {section}"
    );
}
