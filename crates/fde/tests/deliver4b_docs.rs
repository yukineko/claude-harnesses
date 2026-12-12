// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R7 of the amended spec fde-deliver4, the new acceptance items only:
//! (a) docs/DESIGN-fde-autonomous-run.md has `- 未対応:` lines for the CR-only
//! forms and a `- 過剰伏せ字（既知）:` line for
//! `login --no-token-cache --password S3crA`; (b) the A6 text of
//! docs/specs/fde-deliver.toml describes R1(a): a long-option-looking word after
//! `--<secret name>` is its value, and a secret-named such word also continues
//! the scan. Run: `cargo test -p fde --test deliver4b_docs`.
//!
//! Words the test looks for (the spec names the forms, not the Japanese
//! wording, so these needles are the test author's choice):
//!  * Bearer CR line: starts `- 未対応:`, holds `Bearer` and `CR`.
//!  * CR-only heredoc line: starts `- 未対応:`, holds `heredoc`, `CR` and one of
//!    `CR のみ`, `CR だけ`, `CR-only`, `CR only`, `CR 単独`, `単独の CR`; it is
//!    not the Bearer line.
//!  * over-redaction line: starts `- 過剰伏せ字（既知）:`, holds
//!    `login --no-token-cache --password S3crA`.
//!  * A6 line: holds `秘密名` and one of `継続`, `続け`, `continue`.

use std::fs;
use std::path::PathBuf;

fn repo_file(rel: &str) -> String {
    let p: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

#[test]
fn the_cr_only_forms_are_listed_as_open_items() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let open: Vec<&str> = doc.lines().filter(|l| l.starts_with("- 未対応:")).collect();
    let bearer: Option<&str> = open
        .iter()
        .copied()
        .find(|l| l.contains("Bearer") && l.contains("CR"));
    assert!(
        bearer.is_some(),
        "no `- 未対応:` line names a scheme word (`Bearer`) followed by a CR; lines: {open:?}"
    );
    let heredoc = open.iter().copied().find(|l| {
        l.contains("heredoc")
            && l.contains("CR")
            && [
                "CR のみ",
                "CR だけ",
                "CR-only",
                "CR only",
                "CR 単独",
                "単独の CR",
            ]
            .iter()
            .any(|w| l.contains(w))
            && Some(*l) != bearer
    });
    assert!(
        heredoc.is_some(),
        "no `- 未対応:` line names a heredoc with CR-only line breaks; lines: {open:?}"
    );
}

#[test]
fn the_valueless_flag_over_redaction_is_recorded() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let lines: Vec<&str> = doc
        .lines()
        .filter(|l| l.starts_with("- 過剰伏せ字（既知）:"))
        .collect();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("login --no-token-cache --password S3crA")),
        "no `- 過剰伏せ字（既知）:` line names `login --no-token-cache --password S3crA`; lines: {lines:?}"
    );
}

#[test]
fn the_a6_text_describes_the_value_rule_and_the_continue_rule() {
    let text = repo_file("docs/specs/fde-deliver.toml");
    let lines: Vec<&str> = text.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.trim() == "id = \"A6\"")
        .expect("id = \"A6\"");
    let a6 = lines[i + 1];
    assert!(
        a6.contains("長いオプション"),
        "the A6 line must say a long-option-looking word is a value: {a6}"
    );
    assert!(
        a6.contains("秘密名") && ["継続", "続け", "continue"].iter().any(|w| a6.contains(w)),
        "the A6 line must describe the continue rule (a secret-named value word continues the scan): {a6}"
    );
}
