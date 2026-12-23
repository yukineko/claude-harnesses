// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-deliver: every statement is tied to an evidence ID
//! (`EV-<n>` = 1-based position in the ledger, `SPEC-<12hex>[-<req>[-A<n>]]`,
//! 40-hex commit). Run: `cargo test -p fde --test deliver_ids`.
//!
//! The ledger is written directly (never `fde evidence`). Refusals assert the
//! `fde deliver:` prefix; each is paired with a positive deliver.
//!
//! Not tested: "an EV position beyond the number of ledger records exits 2"
//! (a ledger of N records cannot produce position > N through the binary, so
//! the case has no input); that the three ID kinds are the ONLY IDs (not
//! observable from outside).
//!
//! Reading chosen for "fixed sentences" (R3 acceptance 5): the fixed sections
//! are `## 1. この文書について` of both documents and `## 4. 記録されていないこと`
//! of the report; they must be byte-identical for two unrelated targets.

mod common;
mod deliver_support;

use std::collections::BTreeMap;

use common::git;
use deliver_support::*;

fn complete_std() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "complete");
    fx
}

/// Rows keyed by (req, cmd, exit) -> evidence IDs in file order.
fn ids_by_key(rows: &[Vec<String>]) -> BTreeMap<(String, String, String), Vec<String>> {
    let mut m: BTreeMap<_, Vec<String>> = BTreeMap::new();
    for r in &rows[1..] {
        m.entry((r[0].clone(), r[1].clone(), r[3].clone()))
            .or_default()
            .push(r[5].clone());
    }
    m
}

#[test]
fn csv_ev_id_is_the_one_based_ledger_position() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "c1"),   // EV-1
        green("R1", "c1"), // EV-2
        pass("R2", "c2p"), // EV-3
        red("R2", "c2"),   // EV-4
        green("R2", "c2"), // EV-5
    ]);
    fx.assert_report(0, "premise");
    let rows = fx.deliver_docs().rows();
    let got = ids_by_key(&rows);
    let want: BTreeMap<_, _> = [
        (("R1", "c1", "1"), "EV-1"),
        (("R1", "c1", "0"), "EV-2"),
        (("R2", "c2p", "0"), "EV-3"),
        (("R2", "c2", "1"), "EV-4"),
        (("R2", "c2", "0"), "EV-5"),
    ]
    .into_iter()
    .map(|((a, b, c), id)| {
        (
            (a.to_string(), b.to_string(), c.to_string()),
            vec![id.to_string()],
        )
    })
    .collect();
    assert_eq!(got, want, "every row carries EV-<ledger position>");
}

#[test]
fn old_epoch_records_keep_their_ledger_positions_and_leave_gaps() {
    let fx = Fx::human(&std_spec());
    fx.append(&[red("R1", "old1"), green("R1", "old1")]); // EV-1, EV-2 (old epoch)
    fx.commit_empty("move on");
    fx.reratify_with_change();
    fx.append(&[
        red("R1", "n1"),   // EV-3
        green("R1", "n1"), // EV-4
        red("R2", "n2"),   // EV-5
        green("R2", "n2"), // EV-6
    ]);
    fx.assert_report(0, "premise: new epoch complete, old records ignored");
    let rows = fx.deliver_docs().rows();
    let ids: Vec<&str> = rows[1..].iter().map(|r| r[5].as_str()).collect();
    assert_eq!(
        ids,
        vec!["EV-3", "EV-4", "EV-5", "EV-6"],
        "positions in the whole ledger, gaps allowed"
    );
    assert!(
        rows.iter().all(|r| !r[1].starts_with("old")),
        "no row of the old epoch"
    );
}

#[test]
fn identical_records_get_distinct_ids_and_appending_keeps_existing_ids() {
    let fx = Fx::human(&std_spec());
    fx.append(&[
        red("R1", "c1"),
        red("R1", "c1"),
        green("R1", "c1"),
        green("R1", "c1"),
        red("R2", "c2"),
        green("R2", "c2"),
    ]);
    fx.assert_report(0, "premise");
    let first = fx.deliver_docs().rows();
    assert_eq!(first.len(), 1 + 6, "two identical records are two rows");
    let k = ids_by_key(&first);
    let dup = &k[&("R1".into(), "c1".into(), "1".into())];
    assert_eq!(dup.len(), 2);
    assert_ne!(dup[0], dup[1], "identical records, distinct IDs");
    fx.append(&[red("R2", "extra"), green("R2", "extra")]); // EV-7, EV-8
    fx.assert_report(0, "premise: still complete");
    // want 216df6c4: the first delivery left its record in the target and
    // `deliver` never overwrites a differing one. The user's steps: commit the
    // record, remove the stale trace, commit, deliver again.
    let dir = "docs/specs/fde/deliver-fixture";
    let stale = format!("{dir}/traceability.csv");
    common::git(&fx.root, &["add", dir]);
    common::git(&fx.root, &["commit", "-q", "-m", "delivery record"]);
    common::git(&fx.root, &["rm", "-q", &stale]);
    common::git(&fx.root, &["commit", "-q", "-m", "drop the stale trace"]);
    let second = fx.deliver_docs().rows();
    let k2 = ids_by_key(&second);
    for (key, ids) in &k {
        assert_eq!(
            &k2[key], ids,
            "existing IDs unchanged by an appended record: {key:?}"
        );
    }
    assert_eq!(second.len(), first.len() + 2);
}

#[test]
fn every_statement_row_resolves_to_a_csv_row_a_spec_id_or_a_commit() {
    let spec = spec_text(&[
        ("R1", "first requirement", &["alpha", "beta", "gamma"]),
        ("R2.sub-x_1", "second requirement", &["delta"]),
    ]);
    let fx = Fx::human(&spec);
    fx.complete();
    fx.assert_report(0, "premise");
    let d = fx.deliver_docs();
    let csv_ids: Vec<String> = d.rows()[1..].iter().map(|r| r[5].clone()).collect();
    // report table: every body row has EV ids, all present in the csv
    let table = table_body(&section(&d.report_md, "3."));
    assert_eq!(table.len(), 2, "one body row per requirement: {table:?}");
    for (row, id) in table.iter().zip(["R1", "R2.sub-x_1"]) {
        assert_eq!(row[0].trim_matches('`'), id);
        let evs = ev_ids(&row.join(" "));
        assert!(!evs.is_empty(), "row {row:?} must carry EV ids");
        for e in evs {
            assert!(
                csv_ids.contains(&format!("EV-{e}")),
                "EV-{e} must be a csv row"
            );
        }
    }
    // spec sections
    let fp12 = fx.fp12();
    let r1 = req_section(&d.spec_md, "R1");
    assert!(
        r1.contains(&format!("SPEC-{fp12}-R1")),
        "R1 section lacks its SPEC id: {r1}"
    );
    for n in 1..=3 {
        assert!(
            r1.contains(&format!("SPEC-{fp12}-R1-A{n}")),
            "criterion A{n} lacks its id: {r1}"
        );
    }
    assert!(
        !r1.contains(&format!("SPEC-{fp12}-R1-A4")),
        "no criterion 4: {r1}"
    );
    let r2 = req_section(&d.spec_md, "R2.sub-x_1");
    assert!(r2.contains(&format!("SPEC-{fp12}-R2.sub-x_1")), "{r2}");
    assert!(r2.contains(&format!("SPEC-{fp12}-R2.sub-x_1-A1")), "{r2}");
    // every 40-hex object name in the three documents is a commit of the target
    let mut all = String::new();
    for (_, t) in d.all() {
        all.push_str(&t);
        all.push('\n');
    }
    let commits = hex_runs(&all, 40);
    assert!(!commits.is_empty(), "the documents must carry commit ids");
    for c in commits {
        assert_eq!(
            git(&fx.root, &["cat-file", "-t", &c]).trim(),
            "commit",
            "{c} must be a commit"
        );
    }
}

#[test]
fn requirement_without_acceptance_criteria_says_so_with_its_spec_id() {
    let spec = spec_text(&[
        ("R1", "has criteria", &["only one"]),
        ("R2", "has none", &[]),
    ]);
    let fx = Fx::human(&spec);
    fx.complete();
    fx.assert_report(0, "premise");
    let d = fx.deliver_docs();
    let fp12 = fx.fp12();
    let r2 = req_section(&d.spec_md, "R2");
    assert!(
        r2.contains("仕様に記載なし"),
        "must say 仕様に記載なし: {r2}"
    );
    assert!(
        r2.contains(&format!("SPEC-{fp12}-R2")),
        "with its SPEC id: {r2}"
    );
    assert!(
        !r2.contains(&format!("SPEC-{fp12}-R2-A")),
        "no invented criterion: {r2}"
    );
    let r1 = req_section(&d.spec_md, "R1");
    assert!(
        !r1.contains("仕様に記載なし"),
        "a requirement with criteria must not say so: {r1}"
    );
}

#[test]
fn requirement_ids_outside_the_allowed_charset_are_undetermined() {
    let twin = Fx::human(&std_spec());
    twin.complete();
    let tod = out_dir();
    assert_ok_three(&twin.deliver(&tod.path), &tod.path);
    for bad in ["R 1", "R/1", "R1|x", "R1\n## fake"] {
        let spec = spec_text(&[(bad, "odd id", &["a"])]);
        let fx = Fx::human(&spec);
        fx.append(&[red(bad, "cmd"), green(bad, "cmd")]);
        fx.assert_report(
            0,
            &format!("premise: the installed report accepts the id {bad:?}"),
        );
        let od = out_dir();
        let o = fx.deliver(&od.path);
        assert_refused(&o, 2, &format!("bad requirement id {bad:?}"));
        assert_empty_dir(&od.path, "bad requirement id");
    }
}

/// Control (passes today): the ledger shapes used above are accepted by the
/// installed `fde report`, so the red tests are red because of deliver.
#[test]
fn control_ledger_shapes_are_accepted_by_the_installed_report() {
    let old = Fx::human(&std_spec());
    old.append(&[red("R1", "old1"), green("R1", "old1")]);
    old.commit_empty("move on");
    old.reratify_with_change();
    old.assert_report(1, "old epoch only: the new epoch has no evidence");
    old.complete();
    old.assert_report(0, "new epoch complete");
    let dup = Fx::human(&std_spec());
    dup.append(&[
        red("R1", "c"),
        red("R1", "c"),
        green("R1", "c"),
        green("R1", "c"),
        red("R2", "d"),
        green("R2", "d"),
    ]);
    dup.assert_report(0, "identical records");
    other_target();
    let odd = Fx::human(&spec_text(&[("R 1", "odd", &["a"])]));
    odd.append(&[red("R 1", "c"), green("R 1", "c")]);
    odd.assert_report(0, "odd requirement id");
}

// ------------------------------------------------------------ fixed sentences

fn other_target() -> Fx {
    let spec = spec_text(&[("Z9", "something else entirely", &["unrelated criterion"])]);
    let fx = Fx::human(&spec);
    fx.append(&[
        pass("Z9", "other pass"),
        red("Z9", "other cmd").dirty(),
        red("Z9", "other cmd"),
        green("Z9", "other cmd"),
    ]);
    fx.assert_report(0, "premise: second target");
    fx
}

#[test]
fn fixed_sections_are_byte_identical_across_unrelated_targets() {
    let a = complete_std().deliver_docs();
    let b = other_target().deliver_docs();
    let fixed = |d: &Docs| -> Vec<(&'static str, String)> {
        vec![
            ("test-spec 1", section(&d.spec_md, "1.")),
            ("test-report 1", section(&d.report_md, "1.")),
            ("test-report 4", section(&d.report_md, "4.")),
        ]
    };
    for ((name, x), (_, y)) in fixed(&a).into_iter().zip(fixed(&b)) {
        assert!(
            x.trim().chars().count() > 30,
            "{name} must not be empty: {x:?}"
        );
        assert_eq!(x, y, "{name}: fixed text must not depend on the target");
    }
}

#[test]
fn report_reading_guide_explains_ev_and_spec_ids() {
    let d = complete_std().deliver_docs();
    let g = section(&d.report_md, "1.");
    assert!(g.contains("EV-"), "guide must explain EV ids: {g}");
    assert!(g.contains("SPEC-"), "guide must explain SPEC ids: {g}");
    assert!(
        g.contains("番目") || g.contains("位置") || g.contains("順"),
        "guide must say EV-n is the n-th ledger record: {g}"
    );
}
