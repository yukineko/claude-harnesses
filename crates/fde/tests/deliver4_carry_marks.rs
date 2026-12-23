// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R6 of spec fde-deliver4: a carried-over RED is marked in test-spec.md and
//! test-report.md as it is in traceability.csv. Wherever either document prints
//! the EV id of a RED record that was carried over, the EV id is followed by one
//! blank and the same marker text as the csv column of the same record
//! (`引き継ぎ (批准 <fp> の失敗記録)`). A RED that was not carried, and every
//! GREEN, are printed as before.
//! Run: `cargo test -p fde --test deliver4_carry_marks`.
//!
//! Reuses tests/change_support and the fixture of tests/change_surfaces.rs: R1
//! and R2 each RED then GREEN, re-ratified after R1 is edited, R1 RED/GREEN
//! again, R2 only a GREEN with the carried CMD. Ledger and ratification are
//! written directly, no `fde evidence` call (A1).
//!
//! Base-commit constants (captured 2026-12-12 on the unchanged tree 28ed2b525,
//! fde 0.1.106), compared after replacing every 40-hex commit id and every temp
//! path (fixture root, its basename, state dir, work dir) with a placeholder
//! (`deliver4_support::normalize`, the normalization chosen over fixing
//! GIT_AUTHOR_DATE/GIT_COMMITTER_DATE and identity):
//!  * OLD_SHAPE_*: the sha256 of test-spec.md and of test-report.md of a target
//!    that never re-ratified (no `carried` field in any record). In
//!    test-report.md the one section-4 line that holds the span
//!    `/Volumes/<ボリューム名>` is dropped before hashing, because fde-deliver4
//!    R2/R7(c) deliberately changes that sentence (a spec conflict: R6 says
//!    "byte-for-byte as before", R7(c) changes a fixed sentence of the same
//!    document; reported to the caller).
//!  * AFTER_EDIT_*: the same hashes of the after-edit scenario with every
//!    marker insertion removed (the documents are otherwise as before).

mod change_support;
mod common;
mod deliver2_support;
mod deliver4_support;
mod deliver_support;

use std::path::Path;

use change_support::*;
use common::{code, show};
use deliver4_support::*;
use deliver_support::{docs, out_dir, Docs};

const OLD_SHAPE_SPEC_SHA: &str = "3b4637ca7ec08e87172abf1f3ac612f26d5745d91b850fdd5fed8136dfb3f83b";
const OLD_SHAPE_REPORT_SHA: &str =
    "1d838b12e5e1d8064d3e76d852b6273a29cc8f91f457d9d9c8c8b9eeb8d112e1";
const AFTER_EDIT_PLAIN_SPEC_SHA: &str =
    "c52072d462d0f5ea10dfdbe2512b1677a5126c08b849010ae4d35f3bef97c84f";
const AFTER_EDIT_PLAIN_REPORT_SHA: &str =
    "9eac2025bb64b0b2fd3902ce73992099027b9d1acb2a03884adcbc4589a562f4";
const AFTER_EDIT_DELEGATED_SPEC_SHA: &str =
    "c52072d462d0f5ea10dfdbe2512b1677a5126c08b849010ae4d35f3bef97c84f";
const AFTER_EDIT_DELEGATED_REPORT_SHA: &str =
    "9eac2025bb64b0b2fd3902ce73992099027b9d1acb2a03884adcbc4589a562f4";

const MARK_HEAD: &str = "引き継ぎ (批准 ";
const MARK_TAIL: &str = " の失敗記録)";

struct Scn {
    ch: Ch,
    docs: Docs,
    old_fp: String,
    old_red: usize,
    new_red: usize,
    greens: Vec<usize>,
}

fn deliver(ch: &Ch, out: &Path) -> std::process::Output {
    ch.fde(&["deliver", "--out", out.to_str().unwrap()])
}

fn scenario(mode: Mode) -> Scn {
    let spec = Spec::std();
    let ch = Ch::new(mode, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    if mode == Mode::Delegated {
        ch.accept();
    }
    let old_fp = ch.spec_fp();
    let old_red = ch.positions("R2", "red")[0];
    ch.set_spec(&spec.clone().set_statement("R1", "firsT"));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
    ch.done("R1", "R1-b");
    ch.seed("green", "R2", &ch.cmd("R2-a"));
    if mode == Mode::Delegated {
        ch.accept();
    }
    let od = out_dir();
    let out = deliver(&ch, &od.path);
    assert_eq!(code(&out), Some(0), "[{mode:?}] deliver: {}", show(&out));
    let d = docs(&od.path);
    let new_red = *ch.positions("R1", "red").last().unwrap();
    let mut greens = ch.positions("R1", "green");
    greens.extend(ch.positions("R2", "green"));
    assert_ne!(new_red, old_red, "premise: R1's new RED is a new record");
    Scn {
        ch,
        docs: d,
        old_fp,
        old_red,
        new_red,
        greens,
    }
}

/// Every `EV-<digits>` token of the text: (id, byte index just after the digits).
/// Maximal digits, so `EV-1` is never found inside `EV-12`; `EV-<n>` is no token.
fn ev_tokens(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut v = Vec::new();
    let mut i = 0;
    while i + 3 < b.len() {
        if &b[i..i + 3] == b"EV-" && b[i + 3].is_ascii_digit() {
            let mut j = i + 3;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            v.push((text[i + 3..j].parse().unwrap(), j));
            i = j;
        } else {
            i += 1;
        }
    }
    v
}

/// The marker that directly follows a token ending at `end`: one blank, then
/// `引き継ぎ (批准 <fp> の失敗記録)`.
fn marker_after(text: &str, end: usize) -> Option<String> {
    let rest = &text[end..];
    let r = rest.strip_prefix(' ')?;
    if !r.starts_with(MARK_HEAD) {
        return None;
    }
    let close = r.find(MARK_TAIL)? + MARK_TAIL.len();
    Some(r[..close].to_string())
}

fn csv_marker_of(d: &Docs, ev: usize) -> String {
    let rows = d.rows();
    let want = format!("EV-{ev}");
    let row = rows
        .iter()
        .find(|r| r.contains(&want))
        .unwrap_or_else(|| panic!("no csv row with {want}: {rows:?}"));
    // fde-t15 A3: `kind` is the last column; the carry column is found by its
    // header name, not by position.
    let col = rows[0]
        .iter()
        .position(|h| h == "引き継ぎ")
        .unwrap_or_else(|| panic!("no 引き継ぎ column in the csv header: {:?}", rows[0]));
    row[col].clone()
}

fn strip_markers(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find(&format!(" {MARK_HEAD}")) {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find(MARK_TAIL) {
            Some(j) => rest = &after[j + MARK_TAIL.len()..],
            None => {
                rest = &rest[i..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn paths_of(ch: &Ch) -> Vec<String> {
    let mut v = Vec::new();
    for p in [ch.state.clone(), ch.root.clone(), ch.work.clone()] {
        v.extend(path_forms(&p));
    }
    v.push(ch.root.file_name().unwrap().to_string_lossy().into_owned());
    v.sort_by_key(|s| std::cmp::Reverse(s.len()));
    v
}

// ----------------------------------------------------------------- the marks

#[test]
fn the_extractor_matches_whole_ev_tokens_only() {
    assert_eq!(
        ev_tokens("EV-1 and EV-12, `EV-<n>` EV-"),
        vec![(1, 4), (12, 14)]
    );
    let t = "EV-1 引き継ぎ (批准 ab の失敗記録) EV-12";
    assert_eq!(
        marker_after(t, 4).as_deref(),
        Some("引き継ぎ (批准 ab の失敗記録)")
    );
    assert_eq!(marker_after(t, t.len()), None);
}

#[test]
fn test_report_marks_the_carried_red_with_the_csv_marker() {
    for mode in [Mode::Delegated, Mode::Plain] {
        let s = scenario(mode);
        let csv = csv_marker_of(&s.docs, s.old_red);
        assert_eq!(
            csv,
            format!("{MARK_HEAD}{}{MARK_TAIL}", &s.old_fp[..8]),
            "[{mode:?}] premise: the csv cell of R2's carried RED"
        );
        let t = &s.docs.report_md;
        let hits: Vec<usize> = ev_tokens(t)
            .into_iter()
            .filter(|(id, _)| *id == s.old_red)
            .map(|(_, e)| e)
            .collect();
        assert!(
            !hits.is_empty(),
            "[{mode:?}] test-report.md must print R2's carried RED EV-{}",
            s.old_red
        );
        for e in hits {
            assert_eq!(
                marker_after(t, e).as_deref(),
                Some(csv.as_str()),
                "[{mode:?}] EV-{} in test-report.md must be followed by one blank and {csv:?}: {:?}",
                s.old_red,
                &t[e..(e + 60).min(t.len())]
            );
        }
    }
}

#[test]
fn test_spec_marks_the_carried_red_with_the_csv_marker_and_counts_match() {
    for mode in [Mode::Delegated, Mode::Plain] {
        let s = scenario(mode);
        let csv = csv_marker_of(&s.docs, s.old_red);
        let t = &s.docs.spec_md;
        let carried: Vec<usize> = ev_tokens(t)
            .into_iter()
            .filter(|(id, _)| *id == s.old_red)
            .map(|(_, e)| e)
            .collect();
        assert!(
            !carried.is_empty(),
            "[{mode:?}] test-spec.md must print R2's carried RED EV-{} (count at least 1)",
            s.old_red
        );
        for e in &carried {
            assert_eq!(
                marker_after(t, *e).as_deref(),
                Some(csv.as_str()),
                "[{mode:?}] EV-{} in test-spec.md must carry the csv marker: {:?}",
                s.old_red,
                &t[*e..(*e + 60).min(t.len())]
            );
        }
        let markers = t.matches(MARK_HEAD).count();
        assert_eq!(
            markers,
            carried.len(),
            "[{mode:?}] the marker count of test-spec.md equals the carried RED EV ids it prints"
        );
    }
}

#[test]
fn a_new_red_and_every_green_are_never_followed_by_the_marker() {
    for mode in [Mode::Delegated, Mode::Plain] {
        let s = scenario(mode);
        let mut not_marked = vec![s.new_red];
        not_marked.extend(&s.greens);
        for (name, t) in [
            ("test-spec.md", &s.docs.spec_md),
            ("test-report.md", &s.docs.report_md),
        ] {
            for (id, e) in ev_tokens(t) {
                if not_marked.contains(&id) {
                    assert_eq!(
                        marker_after(t, e),
                        None,
                        "[{mode:?}] {name}: EV-{id} is a new RED or a GREEN and gets no marker"
                    );
                }
            }
        }
    }
}

#[test]
fn the_documents_without_the_markers_are_the_documents_of_the_base_commit() {
    for (mode, want_spec, want_report) in [
        (
            Mode::Plain,
            AFTER_EDIT_PLAIN_SPEC_SHA,
            AFTER_EDIT_PLAIN_REPORT_SHA,
        ),
        (
            Mode::Delegated,
            AFTER_EDIT_DELEGATED_SPEC_SHA,
            AFTER_EDIT_DELEGATED_REPORT_SHA,
        ),
    ] {
        let s = scenario(mode);
        let paths = paths_of(&s.ch);
        let ps: Vec<&str> = paths.iter().map(String::as_str).collect();
        let report = without_baseline(&strip_markers(&s.docs.report_md));
        let report = report
            .lines()
            .filter(|l| !l.contains("`/Volumes/<ボリューム名>`"))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(
            norm_sha(&without_req_fp(&strip_markers(&s.docs.spec_md)), &ps),
            want_spec,
            "[{mode:?}] test-spec.md minus markers"
        );
        assert_eq!(
            norm_sha(&report, &ps),
            want_report,
            "[{mode:?}] test-report.md minus markers"
        );
    }
}

// --------------------------------------------------------------- old shape

#[test]
fn old_shape_a_target_that_never_re_ratified_gets_documents_without_any_marker() {
    let fx = deliver2_support::fixture("s", &["a"], &["echo a", "echo b"]);
    let d = fx.deliver_docs();
    for (name, t) in [
        ("test-spec.md", &d.spec_md),
        ("test-report.md", &d.report_md),
    ] {
        assert!(
            !t.contains("引き継ぎ"),
            "{name} of a delivery with nothing carried over has no marker"
        );
    }
    let mut paths = path_forms(&fx.root);
    paths.extend(path_forms(&fx.state));
    paths.push(fx.root.file_name().unwrap().to_string_lossy().into_owned());
    paths.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let ps: Vec<&str> = paths.iter().map(String::as_str).collect();
    let report = without_baseline(&d.report_md);
    let report = report
        .lines()
        .filter(|l| !l.contains("`/Volumes/<ボリューム名>`"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        norm_sha(&without_req_fp(&d.spec_md), &ps),
        OLD_SHAPE_SPEC_SHA,
        "test-spec.md is byte-equal to the base commit's"
    );
    assert_eq!(
        norm_sha(&report, &ps),
        OLD_SHAPE_REPORT_SHA,
        "test-report.md is byte-equal to the base commit's (section-4 volume line excepted)"
    );
}

/// The pinned test-spec.md shas are of the shape before the per-requirement
/// fingerprint line (DoD-C1 A2, want a4aec83a) existed; drop exactly those
/// lines (their presence is asserted in dodc1_a2_req_fingerprint.rs).
fn without_req_fp(t: &str) -> String {
    t.split_inclusive('\n')
        .filter(|l| !l.starts_with("- 要件 fingerprint ("))
        .collect()
}

/// The pinned shas are of the shape before the regression-baseline section
/// (want fdb505bf) existed; cut that section (it carries the per-run HEAD).
fn without_baseline(t: &str) -> String {
    let (Some(a), Some(b)) = (
        t.find("\n## 回帰ベースライン\n"),
        t.find("\n## 4. 記録されていないこと"),
    ) else {
        return t.to_owned();
    };
    format!("{}{}", &t[..a], &t[b..])
}
