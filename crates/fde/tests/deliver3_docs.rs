// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R6 of spec fde-deliver3: the open-items record and the descriptions of the
//! behavior are brought up to date in the same commit.
//! Run: `cargo test -p fde --test deliver3_docs`.
//!
//! Reads docs/DESIGN-fde-autonomous-run.md, docs/specs/fde-deliver.toml,
//! docs/specs/fde-deliver2.toml and crates/fde/src/deliver/text.rs from
//! `CARGO_MANIFEST_DIR/../..` as text; `fde` is never run.
//!
//! Fails today: no marker, no new section, no annotation, the A6 and R5
//! statement lines and the `key_names` doc comment still describe the old
//! behavior.

use std::fs;
use std::path::PathBuf;

const MARKER: &str = "【fde-deliver3 で解消】";

fn repo_file(rel: &str) -> String {
    let p: PathBuf = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

fn heading_level(l: &str) -> Option<usize> {
    let n = l.chars().take_while(|c| *c == '#').count();
    (n > 0 && l[n..].starts_with(' ')).then_some(n)
}

/// The lines under the first heading that contains `needle`, up to the next
/// heading of the same or a higher level.
fn section_under(text: &str, needle: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| heading_level(l).is_some() && l.contains(needle))
        .unwrap_or_else(|| panic!("no heading contains {needle:?}"));
    let level = heading_level(lines[start]).unwrap();
    lines[start + 1..]
        .iter()
        .take_while(|l| heading_level(l).is_none_or(|n| n > level))
        .map(|l| l.to_string())
        .collect()
}

#[test]
fn every_closed_leak_carries_the_marker_on_its_line() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let sec = section_under(&doc, "fde-deliver2 後も開いたままの項目");
    let items = [
        "TOKEN := v",
        "--token <<EOF",
        "--token -v",
        "OAuth v",
        "/users/<名前>",
        "/./Users/<名前>",
        "/var/home/<名前>",
        "%2FUsers%2F<名前>",
        "vscode-insiders://file/Users/<名前>",
        "/Volumes/<ボリューム名>/Users/<名前>",
        "file:///Users/n",
    ];
    let missing: Vec<&str> = items
        .iter()
        .copied()
        .filter(|it| !sec.iter().any(|l| l.contains(it) && l.contains(MARKER)))
        .collect();
    assert!(
        missing.is_empty(),
        "no line holds both the marker {MARKER} and each of {missing:?}; section:\n{}",
        sec.join("\n")
    );
}

#[test]
fn a_new_section_lists_what_stays_open() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let sec = section_under(&doc, "fde-deliver3 後も開いたままの項目");
    let open: Vec<&String> = sec
        .iter()
        .filter(|l| l.contains("未対応") || l.contains("過剰伏せ字"))
        .collect();
    assert!(
        open.len() >= 5,
        "at least five lines contain 未対応 or 過剰伏せ字, found {}:\n{}",
        open.len(),
        sec.join("\n")
    );
    // Re-anchored by fde-deliver4 (R7, A8; the requirement changed, not to pass):
    // four of these five items are closed by fde-deliver4 R1-R3 and so keep their
    // `- 未対応:` prefix and carry 【fde-deliver4 で解消】; only the known
    // over-redaction (`GET /users/me`) stays open and carries no such mark.
    let wants: [(&str, Vec<&str>, bool); 5] = [
        (
            "secret that looks like a long option",
            vec!["--token --abc"],
            true,
        ),
        ("volume name with a space", vec!["空白", "/Volumes/"], true),
        ("percent-encoded dot segments", vec!["%2e"], true),
        (
            "known over-redaction (A7)",
            vec!["GET /users/me", "GET ~"],
            false,
        ),
        ("dot-dot segments, unobserved", vec!["/../Users/"], true),
    ];
    for (what, needles, closed_by_deliver4) in wants {
        let line = open
            .iter()
            .find(|l| needles.iter().all(|n| l.contains(n)))
            .unwrap_or_else(|| {
                panic!("no open-item line for {what} holding {needles:?}; lines: {open:?}")
            });
        assert_eq!(
            line.contains("【fde-deliver4 で解消】"),
            closed_by_deliver4,
            "{what}: the fde-deliver4 mark must be present exactly when fde-deliver4 closed it: {line}"
        );
    }
}

#[test]
fn deliver2_spec_lines_are_annotated() {
    let text = repo_file("docs/specs/fde-deliver2.toml");
    let lines: Vec<&str> = text.lines().collect();
    for n in [94usize, 105, 218] {
        let l = lines.get(n - 1).copied().unwrap_or("");
        assert!(
            l.contains("fde-deliver3"),
            "docs/specs/fde-deliver2.toml line {n} must carry `fde-deliver3`: {l}"
        );
        assert!(
            l.contains("A9"),
            "docs/specs/fde-deliver2.toml line {n} must also carry `A9`: {l}"
        );
    }
}

/// The line right after the line `id = "<id>"` of fde-deliver.toml.
fn statement_line_after(text: &str, id: &str) -> String {
    let want = format!("id = \"{id}\"");
    let lines: Vec<&str> = text.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.trim() == want)
        .unwrap_or_else(|| panic!("no line {want}"));
    lines[i + 1].to_string()
}

#[test]
fn the_fde_deliver_spec_describes_the_new_behavior() {
    let text = repo_file("docs/specs/fde-deliver.toml");
    let a6 = statement_line_after(&text, "A6");
    let r5 = statement_line_after(&text, "R5");
    for w in ["OAuth", "Negotiate", ":="] {
        assert!(a6.contains(w), "the A6 statement line must contain {w:?}");
    }
    assert!(
        r5.contains("/var/home/"),
        "the R5 statement line must contain `/var/home/`"
    );
    assert!(
        !a6.contains("`/Volumes/ボリューム名/Users/名前` は対象外"),
        "the A6 statement line must not keep the sentence that says the Volumes spelling is not covered"
    );
}

#[test]
fn the_key_names_doc_comment_lists_the_new_scheme_words() {
    let src = repo_file("crates/fde/src/deliver/text.rs");
    let lines: Vec<&str> = src.lines().collect();
    let f = lines
        .iter()
        .position(|l| l.starts_with("fn key_names("))
        .expect("fn key_names");
    let mut doc: Vec<&str> = Vec::new();
    let mut i = f;
    while i > 0 && lines[i - 1].trim_start().starts_with("///") {
        i -= 1;
        doc.push(lines[i].trim_start().trim_start_matches("///").trim());
    }
    doc.reverse();
    let doc = doc.join(" ");
    assert!(
        doc.contains("OAuth") && doc.contains("Negotiate"),
        "the doc comment of key_names must name OAuth and Negotiate: {doc}"
    );
    assert!(
        !doc.contains("`Digest`, any case"),
        "the old four-word list (ending in `Digest`, any case) must not remain: {doc}"
    );
}
