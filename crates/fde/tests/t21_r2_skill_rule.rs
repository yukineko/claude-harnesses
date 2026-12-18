// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t21 R2: the SKILL carries the environment-dependence rule for building
//! apps, and the classify action table (SKILL and README) has a
//! `run-elsewhere` row. Also the R1 acceptance that the contract table in
//! main.rs and README.ja.md document `platforms` / `env-mismatch`.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.
//!
//! What this does NOT prove: that the prose is correct or followed; it only
//! pins that the rule's keywords exist in the right place.

#[path = "common/skill_doc.rs"]
mod skill_doc;

use std::fs;
use std::path::PathBuf;

fn read(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    skill_doc::expand(
        &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display())),
    )
}

/// Heading level of a markdown heading line (`## x` -> 2), None otherwise.
fn level(line: &str) -> Option<usize> {
    let n = line.chars().take_while(|c| *c == '#').count();
    (n > 0 && line[n..].starts_with(' ')).then_some(n)
}

/// The section whose heading line contains `word`: from that heading to the
/// next heading of the same or a higher level.
fn section_by_heading(s: &str, word: &str) -> String {
    let lines: Vec<&str> = s.lines().collect();
    let start = lines
        .iter()
        .position(|l| level(l).is_some() && l.contains(word))
        .unwrap_or_else(|| panic!("no heading containing {word:?}"));
    let lv = level(lines[start]).unwrap();
    let mut out = String::new();
    for l in &lines[start..] {
        if !out.is_empty() && level(l).is_some_and(|x| x <= lv) {
            break;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

fn must_contain(hay: &str, needles: &[&str], what: &str) {
    for n in needles {
        assert!(hay.contains(n), "{what} must contain {n:?}");
    }
}

fn skill() -> String {
    read("skills/fde/SKILL.md")
}

#[test]
fn skill_has_an_environment_dependence_section_with_rules_1_to_3() {
    let sec = section_by_heading(&skill(), "環境依存");
    must_contain(
        &sec,
        &[
            // (1) reasoned skip, no early-return pass
            "理由つきスキップ",
            "早期 return して pass にしない",
            "#[cfg_attr(not(target_os = \"macos\"), ignore",
            "skipif",
            "test.skip",
            // (2) declare platforms, record on the other OS
            "platforms",
            "別 OS",
            // (3) classify before judging a failure real
            "fde run classify",
            "run-elsewhere",
            "この環境では実行していない",
        ],
        "SKILL.md environment-dependence section",
    );
}

#[test]
fn skill_classify_action_list_has_a_run_elsewhere_row() {
    let s = skill();
    assert!(
        s.lines().any(|l| {
            let t = l.trim_start();
            (t.starts_with('-') || t.starts_with('|'))
                && t.contains("`run-elsewhere`")
                && t.contains("env-mismatch")
        }),
        "SKILL.md classify action list needs a row naming `run-elsewhere` and env-mismatch"
    );
}

#[test]
fn readme_classify_action_table_has_a_run_elsewhere_row() {
    let s = read("README.ja.md");
    assert!(
        s.lines().any(|l| {
            let t = l.trim_start();
            t.starts_with('|') && t.contains("`run-elsewhere`") && t.contains("env-mismatch")
        }),
        "README.ja.md classify action table needs a `|` row naming `run-elsewhere` and env-mismatch"
    );
}

#[test]
fn readme_documents_platforms_and_the_not_runnable_section() {
    let s = read("README.ja.md");
    must_contain(
        &s,
        &[
            "`platforms`",
            "`fde: env-mismatch:`",
            "not runnable here (environment)",
        ],
        "README.ja.md",
    );
}

#[test]
fn main_rs_contract_table_documents_platforms_and_env_mismatch() {
    let s = read("src/main.rs");
    let doc: String = s
        .lines()
        .filter(|l| l.starts_with("//!"))
        .collect::<Vec<_>>()
        .join("\n");
    must_contain(
        &doc,
        &[
            "platforms",
            "env-mismatch",
            "not runnable here (environment)",
        ],
        "the `//!` contract table in src/main.rs",
    );
}
