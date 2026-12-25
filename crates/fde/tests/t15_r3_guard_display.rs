// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t15 R3 (display of a regression guard) and A3 (the csv `kind` column is
//! appended last). Run: `cargo test -p fde --test t15_r3_guard_display`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Fixture: a delegated target whose spec has R1 (a normal requirement,
//! RED then GREEN) and R2 (`kind = "guard"`, completed by a single PASS record
//! and nothing else). The ledger is written directly (deliver_support).
//! The current deliver counts per RED CMD, so a PASS-only guard is outside its
//! table; these tests therefore also pin that a PASS-only guard appears.
//!
//! Not asserted here: the exact surrounding wording of the report line; the
//! quoting of an empty `kind` cell is pinned only as "an empty field parses
//! to an empty string" (parse_csv requires every field quoted).

mod common;
mod deliver_support;

use common::{code, show, stdout};
use deliver_support::*;

const GUARD_MARK: &str = "回帰ガード（PASS で完了）";

fn guard_spec() -> String {
    let mut s = spec_text(&[
        ("R1", "normal requirement", &["R1 acceptance"]),
        ("R2", "regression guard requirement", &["R2 acceptance"]),
    ]);
    // `kind` is a requirement key: put it right after R2's statement line.
    let at = s
        .find("statement = \"regression guard requirement\"")
        .unwrap();
    let eol = at + s[at..].find('\n').unwrap();
    s.insert_str(eol + 1, "kind = \"guard\"\n");
    s
}

/// R1 RED then GREEN, R2 a single PASS.
fn complete_with_guard() -> Fx {
    let fx = Fx::delegated(&guard_spec());
    fx.append(&[
        red("R1", "cargo test -p fde --test t_r1"),
        green("R1", "cargo test -p fde --test t_r1"),
        pass("R2", "cargo test -p fde --test t_r2"),
    ]);
    fx
}

fn lines_with<'a>(text: &'a str, id: &str) -> Vec<&'a str> {
    text.lines()
        .filter(|l| {
            l.split(|c: char| !c.is_alphanumeric() && c != '_')
                .any(|w| w == id)
        })
        .collect()
}

#[test]
fn report_marks_only_the_guard_requirement_line() {
    let fx = complete_with_guard();
    let r = fx.report();
    // The exit code is R2's concern; the display is checked whatever it is.
    assert!(code(&r).is_some(), "premise: report exited: {}", show(&r));
    let out = stdout(&r);
    let g = lines_with(&out, "R2");
    assert!(
        g.iter().any(|l| l.contains(GUARD_MARK)),
        "a line naming the guard R2 carries {GUARD_MARK}: {out}"
    );
    let n = lines_with(&out, "R1");
    assert!(!n.is_empty(), "premise: R1 appears in the report: {out}");
    assert!(
        n.iter().all(|l| !l.contains(GUARD_MARK)),
        "no line naming the normal R1 carries the guard mark: {out}"
    );
    assert_eq!(
        out.matches(GUARD_MARK).count(),
        g.iter()
            .map(|l| l.matches(GUARD_MARK).count())
            .sum::<usize>(),
        "the mark appears only on guard lines: {out}"
    );
}

#[test]
fn report_without_any_guard_never_says_guard() {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    let r = fx.report();
    assert_eq!(code(&r), Some(0), "premise: {}", show(&r));
    assert!(
        !stdout(&r).contains("回帰ガード"),
        "no guard in the spec, no guard word in the report: {}",
        show(&r)
    );
}

#[test]
fn deliver_test_report_says_guard_and_lists_the_pass_only_guard() {
    let fx = complete_with_guard();
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    let d = docs(&od.path);
    assert!(
        d.report_md.contains("回帰ガード"),
        "test-report.md names the regression guard: {}",
        d.report_md
    );
    let sec = req_section(&d.report_md, "R2");
    assert!(
        sec.contains("回帰ガード"),
        "R2's own section says it is a guard: {sec}"
    );
    assert!(
        sec.contains("cargo test -p fde --test t_r2"),
        "the PASS-only guard's command is in the report (current deliver only \
         counts per RED CMD): {sec}"
    );
}

#[test]
fn deliver_without_a_guard_has_no_guard_word_in_test_report() {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    let d = fx.deliver_docs();
    assert!(
        !d.report_md.contains("回帰ガード"),
        "no guard requirement, no 回帰ガード: {}",
        d.report_md
    );
}

#[test]
fn csv_has_kind_as_the_last_column_guard_rows_say_guard_normal_rows_empty() {
    let fx = complete_with_guard();
    let d = fx.deliver_docs();
    let rows = d.rows();
    assert_eq!(
        rows[0],
        vec![
            "要件ID",
            "試験コマンド",
            "結果",
            "終了コード",
            "コミット",
            "証跡ID",
            "要件fingerprint",
            "kind"
        ],
        "A3: kind is appended last, the existing columns keep their order"
    );
    assert!(rows.iter().all(|r| r.len() == 8), "8 columns everywhere");
    let r2: Vec<&Vec<String>> = rows[1..].iter().filter(|r| r[0] == "R2").collect();
    assert!(
        !r2.is_empty(),
        "the PASS-only guard has at least one csv row: {rows:?}"
    );
    assert!(
        r2.iter().all(|r| r[7] == "guard"),
        "every R2 row has kind guard: {r2:?}"
    );
    let r1: Vec<&Vec<String>> = rows[1..].iter().filter(|r| r[0] == "R1").collect();
    assert!(!r1.is_empty(), "premise: R1 rows exist");
    assert!(
        r1.iter().all(|r| r[7].is_empty()),
        "normal requirement rows have an empty kind: {r1:?}"
    );
}

#[test]
fn postreview_entry_names_the_guard_id_and_says_guard() {
    let fx = complete_with_guard();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r = fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())]);
    assert_eq!(code(&r), Some(0), "report 0: {}", show(&r));
    let es = ow.entries("fde-deliver");
    assert_eq!(
        es.len(),
        1,
        "exactly one review entry: {} calls",
        ow.calls().len()
    );
    let t = es[0].text();
    assert!(t.contains("R2"), "the entry names the guard id R2: {t}");
    assert!(t.contains("回帰ガード"), "the entry says 回帰ガード: {t}");
}

#[test]
fn postreview_entry_without_a_guard_does_not_say_guard() {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r = fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())]);
    assert_eq!(code(&r), Some(0), "report 0: {}", show(&r));
    let es = ow.entries("fde-deliver");
    assert_eq!(es.len(), 1, "one entry");
    assert!(
        !es[0].text().contains("回帰ガード"),
        "no guard, no 回帰ガード: {}",
        es[0].text()
    );
}
