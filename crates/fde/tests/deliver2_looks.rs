// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 and R5 of spec fde-deliver2: how the delivery documents look.
//! Run: `cargo test -p fde --test deliver2_looks`.
//!
//! R4: data in Markdown is still always in a code span, and the span has no
//! padding space unless CommonMark 0.31.2 section 6.1 needs one (content that
//! begins or ends with a backtick, or begins and ends with a space and is not
//! all spaces). The documents are read as raw text and the spans with the
//! CommonMark reader of `deliver_support` (`md_code_spans`, unit-tested in
//! `deliver2_span_reader`); no Markdown renderer is run (A6).
//! R5: the per-requirement table drops its constant `結果` column, the
//! glossary shows the marker as the span `[REDACTED]`, and traceability.csv is
//! pinned as string literals.
//!
//! Fails today: the span of a plain id or a path is padded (`` ` R1 ` ``), an
//! all-space or one-sided statement is padded, the table has the `結果` column
//! and no sentence, and the glossary writes 「REDACTED」. Passes today
//! (controls): the cases that need the padding are padded, the hostile
//! control, the csv header and `結果` literals, and the refusal of a
//! requirement with only a PASS.
//!
//! Readings of the spec:
//! - "No span has a space after its opening fence or before its closing
//!   fence, except the padded cases": a span with a space on ONE side only is
//!   content (`` ` lead only` `` is written unpadded on purpose), so the
//!   property checked is: a span that has a space on BOTH sides (and is not
//!   all spaces) must be one whose content needs the padding.
//! - The empty-content rule (written as the one-space span) is not testable
//!   through the documents (no data string is empty there); it belongs to the
//!   `md_span` unit test the implementer re-anchors.
//! - "A statement containing ``` `` ```": the fence is one longer than the
//!   longest run (3) and, with no backtick or space at either end, unpadded.

mod common;
mod deliver_support;
use common::{show, stderr};
use deliver_support::*;

/// (statement text, the exact span the document must write for it).
const PADDED: [(&str, &str); 3] = [
    ("`tick start", "`` `tick start ``"),
    (" both sides ", "`  both sides  `"),
    ("end tick`", "`` end tick` ``"),
];
const UNPADDED: [(&str, &str); 4] = [
    ("   ", "`   `"),
    (" lead only", "` lead only`"),
    ("trail only ", "`trail only `"),
    ("has `` double", "```has `` double```"),
];
const HOSTILE: &str = "<script>alert(1)</script> [x](http://e) # h";

/// One requirement per text; the statement and the only acceptance item are
/// the same text, so both are checked.
fn looks_fixture() -> (Fx, Vec<String>) {
    let mut texts: Vec<&str> = PADDED.iter().map(|p| p.0).collect();
    texts.extend(UNPADDED.iter().map(|p| p.0));
    texts.push(HOSTILE);
    let ids: Vec<String> = (1..=texts.len()).map(|i| format!("R{i}")).collect();
    let reqs: Vec<(&str, &str, Vec<&str>)> = ids
        .iter()
        .zip(&texts)
        .map(|(id, t)| (id.as_str(), *t, vec![*t]))
        .collect();
    let owned: Vec<(&str, &str, &[&str])> = reqs
        .iter()
        .map(|(i, s, a)| (*i, *s, a.as_slice()))
        .collect();
    let fx = Fx::human(&spec_text(&owned));
    fx.complete();
    fx.assert_report(0, "premise: every requirement is RED then GREEN");
    (fx, ids)
}

/// The data part of the statement line and of the first acceptance line of a
/// requirement in test-spec.md, as written (span included).
fn written(md: &str, id: &str) -> (String, String) {
    let sec = req_section(md, id);
    let st = sec
        .lines()
        .find(|l| l.starts_with("- 要件文 (SPEC-"))
        .unwrap_or_else(|| panic!("no statement line in {id}:\n{sec}"));
    let st = st.split_once("): ").expect("statement line shape").1;
    let ac = sec
        .lines()
        .find(|l| l.trim_start().starts_with("1. "))
        .unwrap_or_else(|| panic!("no acceptance line in {id}:\n{sec}"));
    let ac = ac.trim_start().strip_prefix("1. ").unwrap();
    let ac = ac.rsplit_once(" (SPEC-").expect("acceptance line shape").0;
    (st.to_string(), ac.to_string())
}

fn check_texts(cases: &[(&str, &str)], first_index: usize) {
    let (fx, ids) = looks_fixture();
    let d = fx.deliver_docs();
    for (k, (text, want)) in cases.iter().enumerate() {
        let id = &ids[first_index + k];
        let (st, ac) = written(&d.spec_md, id);
        for (what, got) in [("statement", st), ("acceptance", ac)] {
            assert_eq!(
                got, *want,
                "{id} {what} of {text:?} is written as exactly {want:?}"
            );
            assert_eq!(
                md_code_spans(&got),
                vec![text.to_string()],
                "{id} {what} is read back as the original text {text:?}"
            );
        }
    }
}

// ------------------------------------------------------------------ R4

#[test]
fn the_spec_id_line_ends_with_the_id_in_a_span_without_padding() {
    let (fx, _) = looks_fixture();
    let d = fx.deliver_docs();
    let sec = section(&d.spec_md, "2.");
    let line = line_with(&sec, &["仕様 ID:"]);
    assert!(
        line.ends_with(": `deliver-fixture`"),
        "the spec id is a span with no space inside the backticks: {line:?}"
    );
}

#[test]
fn the_requirement_id_cell_of_the_table_is_the_bare_span() {
    let (fx, ids) = looks_fixture();
    let d = fx.deliver_docs();
    let sec = section(&d.report_md, "3.");
    let firsts = raw_first_cells(&sec);
    assert_eq!(firsts.len(), ids.len(), "one row per requirement");
    assert_eq!(firsts[0], "`R1`", "row 1 first cell as written");
}

/// First cell of each body row exactly as written (backticks kept), because
/// `table_cells` strips the span backticks. Ids contain no pipe.
fn raw_first_cells(sec: &str) -> Vec<String> {
    sec.lines()
        .filter(|l| l.trim_start().starts_with('|'))
        .skip(2)
        .map(|l| {
            let t = l.trim_start().trim_start_matches('|');
            t.split('|').next().unwrap().trim().to_string()
        })
        .collect()
}

#[test]
fn content_that_needs_the_padding_is_padded_and_read_back_as_the_original() {
    // Control (passes today): the padding is kept where CommonMark needs it.
    check_texts(&PADDED, 0);
}

#[test]
fn content_that_does_not_need_the_padding_is_written_without_it() {
    check_texts(&UNPADDED, PADDED.len());
}

#[test]
fn no_span_is_padded_unless_its_content_needs_it() {
    let (fx, _) = looks_fixture();
    let d = fx.deliver_docs();
    let mut seen = 0;
    for (name, md) in [
        ("test-spec.md", &d.spec_md),
        ("test-report.md", &d.report_md),
    ] {
        for raw in md_code_spans_raw(md) {
            seen += 1;
            let b: Vec<char> = raw.chars().collect();
            let both = b.len() >= 2 && b[0] == ' ' && b[b.len() - 1] == ' ';
            if !both || b.iter().all(|c| *c == ' ') {
                continue;
            }
            let content = &b[1..b.len() - 1];
            let needs = content.first() == Some(&'`')
                || content.last() == Some(&'`')
                || (content.first() == Some(&' ') && content.last() == Some(&' '));
            assert!(
                needs,
                "{name}: the span {raw:?} is padded but its content does not need it"
            );
        }
    }
    assert!(seen > 20, "premise: many spans were read ({seen})");
}

#[test]
fn control_a_hostile_statement_is_only_inside_spans() {
    let (fx, ids) = looks_fixture();
    let d = fx.deliver_docs();
    let id = ids.last().unwrap();
    let (st, ac) = written(&d.spec_md, id);
    for got in [st, ac] {
        assert_eq!(md_code_spans(&got), vec![HOSTILE.to_string()]);
    }
    let outside = strip_code_spans(&d.spec_md);
    for bad in ["<script>", "](http", "[x]"] {
        assert!(!outside.contains(bad), "{bad:?} appears outside a span");
    }
}

// ------------------------------------------------------------------ R5

/// R1: RED EV-1, GREEN EV-2. R2: PASS EV-3, RED EV-4, GREEN EV-5.
fn table_fixture() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        pass("R2", "cmd two pass"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(0, "premise: table fixture is complete");
    fx
}

fn cell_strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn the_table_header_drops_the_result_column() {
    let d = table_fixture().deliver_docs();
    let sec = section(&d.report_md, "3.");
    let header = sec
        .lines()
        .find(|l| l.trim_start().starts_with('|'))
        .unwrap();
    assert_eq!(header, "| 要件ID | 失敗確認 | 合格確認 | 適合済み |");
}

#[test]
fn each_row_keeps_its_ev_ids_and_has_four_cells() {
    let d = table_fixture().deliver_docs();
    let sec = section(&d.report_md, "3.");
    // `table_cells` strips the span backticks, so the id cell reads `R1`.
    assert_eq!(
        table_body(&sec),
        vec![
            cell_strs(&["R1", "EV-1", "EV-2", "なし"]),
            cell_strs(&["R2", "EV-4", "EV-5", "EV-3"]),
        ]
    );
    assert_eq!(raw_first_cells(&sec), cell_strs(&["`R1`", "`R2`"]));
}

#[test]
fn the_constant_result_cell_is_gone_from_the_table() {
    let d = table_fixture().deliver_docs();
    let sec = section(&d.report_md, "3.");
    assert!(
        !sec.contains("| 合格 |"),
        "the cell `| 合格 |` remains:\n{sec}"
    );
}

#[test]
fn a_sentence_between_the_heading_and_the_table_explains_the_completed_requirements() {
    let d = table_fixture().deliver_docs();
    let sec = section(&d.report_md, "3.");
    let before: Vec<&str> = sec
        .lines()
        .take_while(|l| !l.trim_start().starts_with('|'))
        .collect();
    assert!(
        before
            .iter()
            .any(|l| l.contains("合格確認") && l.contains("失敗確認")),
        "no sentence about 合格確認 after 失敗確認 above the table: {before:?}"
    );
}

#[test]
fn the_glossary_shows_the_marker_as_a_span() {
    let d = table_fixture().deliver_docs();
    assert!(
        md_code_spans(&d.spec_md).iter().any(|s| s == "[REDACTED]"),
        "the span `[REDACTED]` is in test-spec.md"
    );
    assert!(
        !d.spec_md.contains("「REDACTED」"),
        "the corner-bracket spelling is gone"
    );
}

#[test]
fn control_traceability_csv_is_pinned_as_literals() {
    let d = table_fixture().deliver_docs();
    let first = d.csv_text().lines().next().unwrap().to_string();
    assert_eq!(
        first,
        "\"要件ID\",\"試験コマンド\",\"結果\",\"終了コード\",\"コミット\",\"証跡ID\",\"要件fingerprint\",\"kind\""
    );
    let rows = d.rows();
    let result_of = |req: &str, cmd: &str, ev: &str| -> String {
        let r = rows[1..]
            .iter()
            .find(|r| r[0] == req && r[1] == cmd && r[5] == ev)
            .unwrap_or_else(|| panic!("no row {req} {cmd} {ev}: {rows:?}"));
        r[2].clone()
    };
    assert_eq!(result_of("R1", "cmd one", "EV-1"), "失敗を確認");
    assert_eq!(result_of("R1", "cmd one", "EV-2"), "合格");
    assert_eq!(
        result_of("R2", "cmd two pass", "EV-3"),
        "合格(失敗確認なし)"
    );
}

#[test]
fn control_a_requirement_with_only_a_pass_is_still_refused() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        pass("R1", "cmd one"),
        red("R2", "cmd two"),
        green("R2", "cmd two"),
    ]);
    fx.assert_report(1, "premise: R1 has only a PASS");
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "PASS only");
    assert!(stderr(&o).contains("R1"), "stderr names R1: {}", show(&o));
    assert!(names_in(&od.path).is_empty(), "nothing is written");
}
