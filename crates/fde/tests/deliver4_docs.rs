// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R7 of spec fde-deliver4: the prose that describes these behaviors is changed
//! in the same commit as the code, and says what stays open.
//! Run: `cargo test -p fde --test deliver4_docs`.
//!
//! Reads docs/DESIGN-fde-autonomous-run.md, docs/specs/fde-deliver.toml and
//! docs/specs/fde-change.toml from `CARGO_MANIFEST_DIR/../..` as text (as
//! tests/deliver3_docs.rs does), and runs `fde deliver` once on a fixture for
//! the section-4 sentence of test-report.md. Items are found by their leading
//! text, not by line number.
//!
//! The new section-4 sentence is quoted here (it is the test author's wording of
//! "the new coverage, naming what is still not covered", R7(c)); the old one is
//! the sentence at crates/fde/src/deliver.rs:579 of the base commit 28ed2b525.
//!
//! The version bump of fde (Cargo.toml, plugin.json, marketplace.json in
//! lockstep) is enforced by the pre-commit gates and is not re-tested here.

mod common;
mod deliver2_support;
mod deliver_support;

use std::fs;
use std::path::PathBuf;

use deliver2_support::fixture;

const MARK: &str = "【fde-deliver4 で解消】";

const OLD_SENTENCE: &str = "- `/Volumes/<ボリューム名>` の名前に空白を含む場合、その下の `Users` や `home` の個人のパスは、伏せ字の対象に含まれず、そのまま書かれることがあります。";
const NEW_SENTENCE: &str = "- `/Volumes/<ボリューム名>` の名前に空白を含む場合も、その下の `Users` や `home` の個人のパスは伏せ字になります。名前に `/` を含む場合は、伏せ字の対象外で、そのまま書かれることがあります。";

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

/// The items of a section: a line starting with `- ` plus its indented
/// continuation lines (the item's last line is its last continuation line).
fn items(sec: &[String]) -> Vec<Vec<String>> {
    let mut v: Vec<Vec<String>> = Vec::new();
    for l in sec {
        if l.starts_with("- ") {
            v.push(vec![l.clone()]);
        } else if l.starts_with(' ') && !l.trim().is_empty() {
            if let Some(last) = v.last_mut() {
                last.push(l.clone());
            }
        }
    }
    v
}

fn last_line(item: &[String]) -> &str {
    item.last().unwrap().trim_end()
}

// ------------------------------------------------------------------- (a) DESIGN

/// Leading text (after `- 未対応: `) of the eight items fde-deliver4 R1-R4 close.
const CLOSED_BY_R1_R4: [&str; 8] = [
    "秘密そのものが長いオプション",
    "名前に空白を含むボリューム",
    "`.` を `%2e` と書いた区切り",
    "`/../Users/<名前>`",
    "CRLF 改行の heredoc",
    "スキーム語の直後が改行",
    "`Volumes` を `%2F` で区切った形",
    "秘密でない heredoc の本文",
];

#[test]
fn each_of_the_eight_closed_deliver3_items_keeps_its_prefix_and_ends_with_the_mark() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let sec = section_under(&doc, "fde-deliver3 後も開いたままの項目");
    let mut problems = Vec::new();
    for key in CLOSED_BY_R1_R4 {
        let lead = format!("- 未対応: {key}");
        let hits: Vec<&String> = sec.iter().filter(|l| l.starts_with(&lead)).collect();
        match hits.as_slice() {
            [l] => {
                if !l.trim_end().ends_with(MARK) {
                    problems.push(format!("{key}: the line must end with {MARK}: {l}"));
                }
            }
            other => problems.push(format!(
                "{key}: want exactly one line starting {lead:?}, found {}",
                other.len()
            )),
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_two_fde_change_items_keep_their_lead_and_end_with_the_mark_on_the_last_line() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let sec = section_under(&doc, "fde-change 後も開いたままの項目");
    let its = items(&sec);
    let mut problems = Vec::new();
    for lead in [
        "- **`fde ratify` の出力の言い回し**",
        "- **引き継ぎの印は traceability.csv だけ**",
    ] {
        match its.iter().find(|i| i[0].starts_with(lead)) {
            None => problems.push(format!("no item starting {lead:?}")),
            Some(i) => {
                if !last_line(i).ends_with(MARK) {
                    problems.push(format!(
                        "{lead}: the item's last line must end with {MARK}: {}",
                        last_line(i)
                    ));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_nested_sandbox_note_and_the_known_over_redactions_stay_open_without_the_mark() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let change = section_under(&doc, "fde-change 後も開いたままの項目");
    let note = items(&change)
        .into_iter()
        .find(|i| i[0].starts_with("- **テストは証跡の CMD の中で `fde evidence` を呼べない**"))
        .expect("the nested-sandbox note");
    let text = note.join("\n");
    assert!(
        !text.contains(MARK),
        "the nested-sandbox note carries no mark: {text}"
    );
    assert!(
        text.contains("`fde evidence` を呼べない"),
        "the note still says `fde evidence` を呼べない"
    );
    let d3 = section_under(&doc, "fde-deliver3 後も開いたままの項目");
    for (what, lead) in [
        (
            "two heredocs in one command section",
            "- 過剰伏せ字（既知）: 同じコマンド区間",
        ),
        ("GET /users/me", "- 過剰伏せ字（既知）: `GET /users/me`"),
    ] {
        let l = d3
            .iter()
            .find(|l| l.starts_with(lead))
            .unwrap_or_else(|| panic!("the old over-redaction line for {what} is gone"));
        assert!(
            !l.contains(MARK),
            "{what} stays open and carries no mark: {l}"
        );
    }
}

#[test]
fn four_new_over_redactions_are_recorded() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let lines: Vec<&str> = doc
        .lines()
        .filter(|l| l.starts_with("- 過剰伏せ字（既知）:"))
        .collect();
    let mut missing = Vec::new();
    let wants: [(&str, Vec<&str>); 4] = [
        ("A2 flag word", vec!["--with-token --hostname h"]),
        ("A3 one volume", vec!["/Volumes/Data foo/Users/alice"]),
        ("A7 scheme + line break", vec!["TOKEN: Basic", "ls -l"]),
        ("R4(b) heredoc union", vec!["heredoc", "秘密でない"]),
    ];
    for (what, needles) in wants {
        let ok = lines
            .iter()
            .any(|l| needles.iter().all(|n| l.contains(n)) && !l.contains("同じコマンド区間"));
        if !ok {
            missing.push(format!("{what}: {needles:?}"));
        }
    }
    assert!(
        missing.is_empty(),
        "no `- 過剰伏せ字（既知）:` line holds each needle set: {missing:?}; lines: {lines:?}"
    );
}

#[test]
fn three_new_limits_are_recorded_as_open_items_without_the_mark() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let open: Vec<&str> = doc
        .lines()
        .filter(|l| l.starts_with("- 未対応:") && !l.contains("【fde-deliver3 で解消】"))
        .collect();
    let wants: [(&str, Vec<&str>); 3] = [
        ("three levels of encoding", vec!["%25252F"]),
        ("a volume name that contains `/`", vec!["ボリューム", "`/`"]),
        (
            "mixed LF/CR heredoc line endings",
            vec!["LF", "CR", "heredoc"],
        ),
    ];
    let mut missing = Vec::new();
    for (what, needles) in wants {
        let hit = open.iter().find(|l| {
            needles.iter().all(|n| l.contains(n))
                && !CLOSED_BY_R1_R4
                    .iter()
                    .any(|k| l.starts_with(&format!("- 未対応: {k}")))
        });
        match hit {
            None => missing.push(format!("{what}: {needles:?}")),
            Some(l) => assert!(
                !l.contains(MARK),
                "{what} stays open and must not carry the mark: {l}"
            ),
        }
    }
    assert!(
        missing.is_empty(),
        "no open `- 未対応:` line for {missing:?}; lines: {open:?}"
    );
}

#[test]
fn no_closed_item_is_left_without_the_mark_and_no_open_item_carries_it() {
    let doc = repo_file("docs/DESIGN-fde-autonomous-run.md");
    let marked: Vec<&str> = doc.lines().filter(|l| l.contains(MARK)).collect();
    // Every marked line is one of the eight deliver3 items or one of the two
    // fde-change items (its last line); nothing else carries the mark.
    let mut stray = Vec::new();
    for l in &marked {
        let eight = CLOSED_BY_R1_R4
            .iter()
            .any(|k| l.starts_with(&format!("- 未対応: {k}")));
        let change_last = l.starts_with("  ") && !l.starts_with("- ");
        if !(eight || change_last) {
            stray.push(*l);
        }
    }
    assert!(
        stray.is_empty(),
        "lines that carry the mark but close nothing listed: {stray:?}"
    );
    assert!(
        marked.len() >= 10,
        "ten items are closed (eight deliver3, two fde-change), {} lines carry the mark",
        marked.len()
    );
}

// ----------------------------------------------------- (b) fde-deliver.toml lines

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
fn the_fde_deliver_spec_lines_describe_the_new_forms() {
    let text = repo_file("docs/specs/fde-deliver.toml");
    let a6 = statement_line_after(&text, "A6");
    let r5 = statement_line_after(&text, "R5");
    let mut problems = Vec::new();
    for w in ["%252F", "%2e", "..", "CRLF"] {
        if !a6.contains(w) {
            problems.push(format!("the A6 statement line lacks {w:?}"));
        }
    }
    if !(a6.contains("Macintosh HD") || a6.contains("空白を含む")) {
        problems.push("the A6 statement line lacks `Macintosh HD` or `空白を含む`".into());
    }
    for w in ["%252F", "%2e", ".."] {
        if !r5.contains(w) {
            problems.push(format!("the R5 statement line lacks {w:?}"));
        }
    }
    if !(r5.contains("Macintosh HD") || r5.contains("空白を含む")) {
        problems.push("the R5 statement line lacks `Macintosh HD` or `空白を含む`".into());
    }
    for (name, l) in [("A6", &a6), ("R5", &r5)] {
        if l.contains("空白を含まない名前") {
            problems.push(format!(
                "the {name} statement line keeps the old sentence that a volume name with a blank is not covered"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

// -------------------------------------------------------- (c) the report sentence

#[test]
fn the_report_has_the_new_section_four_sentence_and_not_the_old_one() {
    let d = fixture("s", &["a"], &["echo x"]).deliver_docs();
    let lines: Vec<&str> = d.report_md.lines().collect();
    assert!(
        lines.contains(&NEW_SENTENCE),
        "test-report.md must hold the whole line {NEW_SENTENCE:?}; section 4:\n{}",
        lines.join("\n")
    );
    assert!(
        !lines.contains(&OLD_SENTENCE),
        "test-report.md must not hold the old line {OLD_SENTENCE:?}"
    );
}

// ------------------------------------------------------ (d) fde-change.toml

fn requirement_text(doc: &str, id: &str) -> String {
    let lines: Vec<&str> = doc.lines().collect();
    let start = lines
        .iter()
        .position(|l| *l == format!("id = \"{id}\""))
        .unwrap_or_else(|| panic!("no `id = \"{id}\"`"));
    lines[start..]
        .iter()
        .enumerate()
        .take_while(|(i, l)| *i == 0 || !l.starts_with("[["))
        .map(|(_, l)| *l)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn fde_change_spec_lists_the_seven_forms_and_the_two_marked_documents() {
    let doc = repo_file("docs/specs/fde-change.toml");
    let r3 = requirement_text(&doc, "R3");
    let a = r3.find("statement = '''").expect("statement") + "statement = '''".len();
    let b = r3[a..].find("'''").expect("statement end") + a;
    let st = &r3[a..b];
    let mut missing = Vec::new();
    for f in [
        "unchanged (carried over): <n> RED record(s)",
        "unchanged, no RED record to take over",
        "changed",
        "changed (<reason>)",
        "added",
        "removed",
        "changed (cannot decide: <reason>)",
    ] {
        if !st.contains(&format!("`{f}`")) {
            missing.push(f);
        }
    }
    assert!(missing.is_empty(), "R3 lacks the forms {missing:?}: {st}");
    let r5 = requirement_text(&doc, "R5");
    for needle in ["test-spec.md", "test-report.md"] {
        assert!(
            r5.contains(needle),
            "the R5 section must name {needle}: {r5}"
        );
    }
}
