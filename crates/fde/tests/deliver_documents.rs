// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R4 of spec fde-deliver: the content of the three documents.
//! Run: `cargo test -p fde --test deliver_documents`.
//!
//! The ledger is written directly (never `fde evidence`). Refusals assert the
//! `fde deliver:` prefix and are paired with a positive deliver.
//!
//! Readings chosen (the spec is ambiguous; listed in the report):
//!  - csv `結果` cell values are exactly `失敗を確認`, `合格`, `合格(失敗確認なし)`
//!    (the parenthesised conditions in the spec are the rule, not the text);
//!  - summary lines are found by a key phrase of the spec's wording
//!    (`未コミット`, `閉じ込めの外`, `伏せ字`, `旧批准`, `異なる`, `納品時点の HEAD`),
//!    their count is the first `N 件`, and EV ids may follow;
//!  - `outside` counts records whose ledger field `confinement` is `outside`;
//!  - "records counted in the report" for the 試験項目 command list = the
//!    last GREEN of each RED CMD (its command and EV id must appear).

mod common;
mod deliver_support;

use common::git;
use deliver_support::*;

const FIXED_SPEC: [&str; 4] = [
    "# テスト仕様書",
    "## 1. この文書について",
    "## 2. 対象",
    "## 3. 試験項目",
];
const FIXED_REPORT: [&str; 6] = [
    "# 試験成績書",
    "## 1. この文書について",
    "## 2. 総括",
    "## 3. 要件別結果",
    "## 回帰ベースライン",
    "## 4. 記録されていないこと",
];

fn has_date_or_time(s: &str) -> bool {
    let b: Vec<char> = s.chars().collect();
    let d = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_digit());
    for i in 0..b.len() {
        let boundary = i == 0 || !b[i - 1].is_ascii_alphanumeric();
        if !boundary {
            continue;
        }
        let sep = |k: usize| matches!(b.get(k), Some('-') | Some('/'));
        if (0..4).all(|k| d(i + k))
            && sep(i + 4)
            && d(i + 5)
            && d(i + 6)
            && sep(i + 7)
            && d(i + 8)
            && d(i + 9)
            && !d(i + 10)
        {
            return true;
        }
        if d(i)
            && (b.get(i + 1) == Some(&':') && d(i + 2) && d(i + 3)
                || d(i + 1) && b.get(i + 2) == Some(&':') && d(i + 3) && d(i + 4))
        {
            return true;
        }
    }
    false
}

/// Ledger with different heads, several records per requirement, R2 first in the ledger.
/// Returns (fixture, H0, H1).
fn multi_head() -> (Fx, String, String) {
    let fx = Fx::human(&std_spec());
    let h0 = fx.head();
    fx.append(&[
        pass("R2", "cargo test -p fde --test p2"),        // EV-1
        red("R2", "cargo test -p fde --test t2").exit(3), // EV-2
        green("R2", "cargo test -p fde --test t2"),       // EV-3
    ]);
    fx.commit_empty("second state");
    let h1 = fx.head();
    fx.append(&[
        red("R1", "cargo test -p fde --test t1"),         // EV-4
        red("R1", "cargo test -p fde --test t1").exit(2), // EV-5
        green("R1", "cargo test -p fde --test t1"),       // EV-6
    ]);
    fx.assert_report(0, "premise: multi-head ledger");
    (fx, h0, h1)
}

// ------------------------------------------------------------ csv

#[test]
fn csv_has_bom_crlf_quoted_cells_the_fixed_header_and_the_expected_rows() {
    let (fx, h0, h1) = multi_head();
    let d = fx.deliver_docs();
    assert!(d.csv_raw.starts_with(&[0xEF, 0xBB, 0xBF]), "BOM first");
    let text = d.csv_text();
    assert!(text.ends_with("\r\n"), "CRLF after the last record");
    let rows = d.rows(); // panics unless every field is quoted and every record ends CRLF
    assert_eq!(
        rows[0],
        CSV_HEADER.to_vec(),
        "fixed 8-column header (要件fingerprint before kind, DoD-C1 A2; kind last, fde-t15 R3/A3)"
    );
    assert!(rows.iter().all(|r| r.len() == 8), "8 columns everywhere");
    assert!(
        rows.iter().all(|r| r[..7].iter().all(|c| !c.is_empty())),
        "no empty cell in the first seven columns (kind is empty for a normal requirement)"
    );
    let want: Vec<Vec<&str>> = vec![
        vec![
            "R1",
            "cargo test -p fde --test t1",
            "失敗を確認",
            "1",
            &h1,
            "EV-4",
            "",
        ],
        vec![
            "R1",
            "cargo test -p fde --test t1",
            "失敗を確認",
            "2",
            &h1,
            "EV-5",
            "",
        ],
        vec![
            "R1",
            "cargo test -p fde --test t1",
            "合格",
            "0",
            &h1,
            "EV-6",
            "",
        ],
        vec![
            "R2",
            "cargo test -p fde --test p2",
            "合格(失敗確認なし)",
            "0",
            &h0,
            "EV-1",
            "",
        ],
        vec![
            "R2",
            "cargo test -p fde --test t2",
            "失敗を確認",
            "3",
            &h0,
            "EV-2",
            "",
        ],
        vec![
            "R2",
            "cargo test -p fde --test t2",
            "合格",
            "0",
            &h0,
            "EV-3",
            "",
        ],
    ];
    // The `要件fingerprint` column (DoD-C1 A2, index 6) is asserted as a full
    // 64-hex value here; its recorded-value check lives in
    // dodc1_a2_req_fingerprint.rs. `want` keeps the seven original columns.
    assert!(
        rows[1..].iter().all(|r| {
            r[6].len() == 64 && r[6].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }),
        "every row carries a full 64-hex requirement fingerprint"
    );
    let got: Vec<Vec<&str>> = rows[1..]
        .iter()
        .map(|r| {
            r.iter()
                .enumerate()
                .filter(|(i, _)| *i != 6)
                .map(|(_, c)| c.as_str())
                .collect()
        })
        .collect();
    assert_eq!(
        got, want,
        "spec requirement order, then ledger order; one row per record"
    );
}

#[test]
fn old_epoch_records_are_not_rows_and_are_counted_in_the_report() {
    let fx = Fx::human(&std_spec());
    fx.append(&[red("R1", "old1"), green("R1", "old1"), pass("R2", "old2")]);
    fx.commit_empty("move on");
    fx.reratify_with_change();
    fx.complete();
    fx.assert_report(0, "premise: new epoch complete");
    let d = fx.deliver_docs();
    let rows = d.rows();
    assert_eq!(rows.len(), 1 + 4, "only the four current-epoch records");
    assert!(rows[1..].iter().all(|r| !r[1].starts_with("old")));
    assert_eq!(count_on(&section(&d.report_md, "2."), &["旧批准"]), 3);
}

#[test]
fn records_with_contradicting_kind_and_exit_code_or_an_empty_cell_are_undetermined() {
    let ok = Fx::human(&std_spec());
    ok.complete();
    let tod = out_dir();
    assert_ok_three(&ok.deliver(&tod.path), &tod.path);
    let cases: Vec<(&str, Vec<Rec>)> = vec![
        (
            "red with exit 0",
            vec![red("R1", "c").exit(0), green("R1", "c")],
        ),
        (
            "green with exit 1",
            vec![red("R1", "c"), green("R1", "c").exit(1)],
        ),
        (
            "pass with exit 1",
            vec![pass("R1", "c").exit(1), red("R1", "c"), green("R1", "c")],
        ),
        ("empty command", vec![red("R1", ""), green("R1", "")]),
    ];
    for (label, mut recs) in cases {
        recs.extend([red("R2", "d"), green("R2", "d")]);
        let fx = Fx::human(&std_spec());
        fx.append(&recs);
        let od = out_dir();
        let o = fx.deliver(&od.path);
        assert_refused(&o, 2, label);
        assert_empty_dir(&od.path, label);
    }
}

// ------------------------------------------------------------ markdown shape

#[test]
fn markdown_documents_have_the_fixed_structure_and_encoding() {
    let (fx, _, _) = multi_head();
    let od = out_dir();
    assert_ok_three(&fx.deliver(&od.path), &od.path);
    let d = docs(&od.path);
    for (name, md, fixed) in [
        ("test-spec.md", &d.spec_md, FIXED_SPEC.to_vec()),
        ("test-report.md", &d.report_md, FIXED_REPORT.to_vec()),
    ] {
        let raw = std::fs::read(od.path.join(name)).unwrap();
        assert!(!raw.starts_with(&[0xEF, 0xBB, 0xBF]), "{name}: no BOM");
        assert!(!md.contains('\r'), "{name}: LF only");
        assert!(md.ends_with('\n'), "{name}: trailing newline");
        let hs: Vec<String> = headings(md)
            .into_iter()
            .filter(|h| !h.starts_with("### "))
            .collect();
        assert_eq!(hs, fixed, "{name}: heading lines, in order");
        assert!(!has_date_or_time(md), "{name}: no date or time");
        for w in ["署名", "押印"] {
            assert!(!md.contains(w), "{name}: no {w} field");
        }
    }
    assert_eq!(
        headings(&d.spec_md)
            .into_iter()
            .filter(|h| h.starts_with("### "))
            .collect::<Vec<_>>(),
        vec!["### R1".to_string(), "### R2".to_string()],
        "one ### section per requirement, in spec order"
    );
    assert!(
        headings(&d.report_md)
            .iter()
            .all(|h| !h.starts_with("### ")),
        "report has no data headings"
    );
    assert!(
        !has_date_or_time(&String::from_utf8_lossy(&d.csv_raw)),
        "csv: no date or time"
    );
}

#[test]
fn test_spec_explains_the_terms_and_names_the_target() {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "premise");
    let d = fx.deliver_docs();
    let s1 = section(&d.spec_md, "1.");
    for term in [
        "要件",
        "受入基準",
        "失敗確認",
        "合格確認",
        "適合済み",
        "伏せ字",
    ] {
        assert!(s1.contains(term), "glossary must define {term}: {s1}");
    }
    assert!(
        s1.contains("証跡 ID") || s1.contains("証跡ID"),
        "glossary must define the evidence ID: {s1}"
    );
    let s2 = section(&d.spec_md, "2.");
    let base = fx.root.file_name().unwrap().to_string_lossy().into_owned();
    assert!(
        s2.contains(&base),
        "対象 names the target repo by the root basename {base:?}: {s2}"
    );
    assert!(
        s2.contains(&fx.spec_fp()),
        "対象 carries the full 64-hex spec fingerprint: {s2}"
    );
    assert!(
        s2.contains("deliver-fixture"),
        "対象 carries the spec id: {s2}"
    );
}

#[test]
fn test_spec_sections_carry_statement_criteria_commands_and_evidence_ids() {
    let (fx, _, _) = multi_head();
    let d = fx.deliver_docs();
    let spec = std_spec();
    let _ = spec;
    let heads: Vec<usize> = ["### R1", "### R2"]
        .iter()
        .map(|h| {
            d.spec_md
                .lines()
                .position(|l| l == *h)
                .expect("section present")
        })
        .collect();
    assert!(heads[0] < heads[1], "spec order");
    for (id, st, acc, cmd, green_ev) in [
        (
            "R1",
            "first requirement",
            ["R1 acceptance one", "R1 acceptance two"],
            "cargo test -p fde --test t1",
            6,
        ),
        (
            "R2",
            "second requirement",
            ["R2 acceptance one", "R2 acceptance two"],
            "cargo test -p fde --test t2",
            3,
        ),
    ] {
        let sec = req_section(&d.spec_md, id);
        assert!(sec.contains(st), "{id}: requirement text: {sec}");
        assert!(sec.contains(cmd), "{id}: the counted test command: {sec}");
        assert!(
            ev_ids(&sec).contains(&green_ev),
            "{id}: the counted GREEN's EV-{green_ev}: {sec}"
        );
        let numbered: Vec<&str> = sec
            .lines()
            .filter(|l| {
                l.trim_start()
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
                    && l.contains(". ")
            })
            .collect();
        for (i, a) in acc.iter().enumerate() {
            let n = i + 1;
            assert!(
                numbered
                    .iter()
                    .any(|l| l.trim_start().starts_with(&format!("{n}. "))
                        && l.contains(a)
                        && l.contains(&format!("-A{n}"))),
                "{id}: numbered item {n} with the criterion and its SPEC id: {numbered:?}"
            );
        }
        let with_ids = numbered.iter().filter(|l| l.contains("-A")).count();
        assert_eq!(
            with_ids,
            acc.len(),
            "{id}: as many numbered criteria as the spec has"
        );
    }
}

// ------------------------------------------------------------ report summary

/// Ledger for the summary-count test. Returns the fixture and HEAD.
fn summary_ledger() -> (Fx, String) {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        pass("R2", "cargo test -p fde --test p2"), // EV-1 clean
        red("R1", "cargo test -p fde --test t1"),  // EV-2 clean
        green("R1", "cargo test -p fde --test t1").dirty(), // EV-3 dirty, superseded
        green("R1", "cargo test -p fde --test t1").conf("outside"), // EV-4 clean, outside
    ]);
    fx.commit_empty("later state");
    fx.append(&[
        red("R2", "cargo test -p fde --test t2")
            .dirty()
            .conf("undetected"), // EV-5 dirty RED
        green("R2", "cargo test -p fde --test t2"), // EV-6
    ]);
    fx.assert_report(0, "premise: summary ledger");
    let head = fx.head();
    (fx, head)
}

#[test]
fn summary_counts_match_the_ledger() {
    let (fx, head) = summary_ledger();
    let d = fx.deliver_docs();
    let s = section(&d.report_md, "2.");
    assert_eq!(first_int_on(&s, &["要件数"]), 2);
    assert_eq!(first_int_on(&s, &["合格"]), 2, "requirements that passed");
    assert_eq!(
        count_on(&s, &["未コミット"]),
        2,
        "dirty records: RED(dirty) and the superseded dirty GREEN"
    );
    let mut evs = ev_ids(&line_with(&s, &["未コミット"]));
    evs.sort();
    assert_eq!(evs, vec![3, 5], "the dirty records' EV ids are listed");
    assert_eq!(
        count_on(&s, &["閉じ込めの外"]),
        1,
        "only confinement=outside, not undetected"
    );
    assert_eq!(count_on(&s, &["伏せ字"]), 0);
    assert_eq!(count_on(&s, &["旧批准"]), 0);
    assert_eq!(
        count_on(&s, &["異なる"]),
        4,
        "records whose head is not the delivery HEAD"
    );
    let head_line = s
        .lines()
        .find(|l| l.contains("納品時点の HEAD") && !l.contains("異なる"))
        .unwrap_or_else(|| panic!("no delivery HEAD line in {s}"));
    assert_eq!(
        hex_runs(head_line, 40),
        vec![head],
        "delivery HEAD = git rev-parse HEAD"
    );
}

#[test]
fn zero_counts_are_written_not_omitted() {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "premise");
    let d = fx.deliver_docs();
    let s = section(&d.report_md, "2.");
    for key in ["未コミット", "閉じ込めの外", "伏せ字", "旧批准", "異なる"] {
        assert_eq!(count_on(&s, &[key]), 0, "{key}: 0 件 must be written");
        assert!(
            ev_ids(&line_with(&s, &[key])).is_empty(),
            "{key}: no EV ids when none"
        );
    }
}

#[test]
fn per_requirement_table_lists_the_same_ev_ids_as_the_csv() {
    let (fx, _) = summary_ledger();
    let d = fx.deliver_docs();
    let sec = section(&d.report_md, "3.");
    let header = sec
        .lines()
        .find(|l| l.trim_start().starts_with('|'))
        .unwrap();
    assert_eq!(
        table_cells(header)
            .iter()
            .map(|c| c.trim_matches('`').to_string())
            .collect::<Vec<_>>(),
        vec!["要件ID", "失敗確認", "合格確認", "適合済み"]
    );
    let body = table_body(&sec);
    assert_eq!(body.len(), 2);
    let rows = d.rows();
    let ids_of = |req: &str, result: &str| -> Vec<String> {
        rows[1..]
            .iter()
            .filter(|r| r[0] == req && r[2] == result)
            .map(|r| r[5].clone())
            .collect()
    };
    for row in &body {
        let req = row[0].trim_matches('`').to_string();
        assert_eq!(row.len(), 4, "four columns: {row:?}");
        for (col, result) in [(1, "失敗を確認"), (2, "合格"), (3, "合格(失敗確認なし)")]
        {
            let cell = row[col].trim_matches('`').to_string();
            let want = ids_of(&req, result);
            if want.is_empty() {
                assert_eq!(cell, "なし", "{req} col {col}");
            } else {
                let got: Vec<String> = cell
                    .split(',')
                    .map(|x| x.trim().trim_matches('`').to_string())
                    .collect();
                assert_eq!(
                    got, want,
                    "{req} col {col} equals the csv rows with that result"
                );
            }
        }
    }
}

#[test]
fn not_recorded_section_states_the_limits() {
    let fx = Fx::human(&std_spec());
    fx.complete();
    let d = fx.deliver_docs();
    let s = section(&d.report_md, "4.");
    assert!(
        s.contains("既知の形式"),
        "redaction is best-effort for known formats only: {s}"
    );
    assert!(
        s.contains("納品前") && s.contains("読"),
        "a person must read it before delivery: {s}"
    );
    assert!(
        s.contains("日時"),
        "test output and run times are not recorded: {s}"
    );
}

/// Control (passes today): the ledger shapes above are accepted by the installed report.
#[test]
fn control_ledger_shapes_are_accepted_by_the_installed_report() {
    let (_, _, _) = multi_head();
    let (fx, head) = summary_ledger();
    assert_eq!(fx.head(), head);
    assert_eq!(git(&fx.root, &["status", "--porcelain"]), "");
}
