// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R9 of spec fde-delegate-all (first half): an undetermined item (exit 2) is
//! recorded as `undetermined` and the run continues; it is never success.
//! Run: `cargo test -p fde --features test-grant-dir --test undetermined_continues`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! An "unreadable evidence record" is a ledger record of the requirement whose
//! `exit_code` is not a number: the ledger file and its schema stay valid, only
//! that requirement's record cannot be read. Today that makes the WHOLE target
//! undetermined (report exit 2, no requirement listing); the contract is that
//! only the item is, and independent items proceed.
//!
//! Not asserted here (spec-internal tension, reported to the coordinator):
//! R8 records the review entry at report exit 0 / push-grant, and R9 says the
//! entry contains the undetermined item. A target with an undetermined item
//! never reaches report exit 0, so the entry content is asserted only
//! conditionally below (IF an entry is recorded in this flow it names the item
//! and the reason); that no entry is lost is not asserted.
//! The SKILL.md stop classes are in delegate_all_skill.rs.

mod common;
mod deliver_support;

use common::{code, show, stdout};
use deliver_support::*;
use serde_json::Value;

/// R1 complete, R2's record unreadable, R3 untouched, R4 depends on R2.
fn spec() -> String {
    let mut s = String::from("[spec]\nid = \"undet-fixture\"\ntitle = \"undet fixture\"\n");
    for (id, deps) in [
        ("R1", ""),
        ("R2", ""),
        ("R3", ""),
        ("R4", "depends_on = [\"R2\"]\n"),
    ] {
        s.push_str(&format!(
            "\n[[requirement]]\nid = \"{id}\"\nstatement = \"requirement {id}\"\nacceptance = [\"{id} acceptance\"]\n{deps}"
        ));
    }
    s
}

fn two_req_spec() -> String {
    std_spec()
}

/// Delegated target: R1 RED then GREEN; R2 has a RED record whose exit_code is
/// garbage.
fn fixture(spec: &str) -> Fx {
    let fx = Fx::delegated(spec);
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        red("R2", "cmd two"),
    ]);
    let mut l = fx.read_ledger();
    let recs = l["records"].as_array_mut().unwrap();
    let last = recs.last_mut().unwrap();
    assert_eq!(last["req"], "R2", "premise: the garbled record is R2's");
    last["exit_code"] = Value::String("oops".into());
    fx.write_ledger(&l);
    fx
}

fn line_of<'a>(text: &'a str, id: &str) -> Option<&'a str> {
    let pre = format!("  {id}:");
    text.lines().find(|l| l.starts_with(&pre))
}

#[test]
fn report_lists_the_unreadable_item_as_undetermined_with_the_reason_and_never_exits_0() {
    let fx = fixture(&two_req_spec());
    let r = fx.report();
    assert_ne!(
        code(&r),
        Some(0),
        "never 0 with an undetermined item: {}",
        show(&r)
    );
    let out = stdout(&r);
    let l2 =
        line_of(&out, "R2").unwrap_or_else(|| panic!("report lists R2 on stdout: {}", show(&r)));
    assert!(l2.contains("undetermined"), "R2 is `undetermined`: {l2}");
    let after = l2.split("undetermined").nth(1).unwrap_or("");
    assert!(
        after.trim_matches(|c: char| !c.is_alphanumeric()).len() >= 8,
        "the verbatim reason follows `undetermined`: {l2}"
    );
    let l1 =
        line_of(&out, "R1").unwrap_or_else(|| panic!("report lists R1 on stdout: {}", show(&r)));
    assert!(l1.contains("RED then GREEN"), "R1 stays GREEN: {l1}");
    assert!(!l1.contains("undetermined"), "R1 is not dragged down: {l1}");
    assert!(
        !out.contains(REVIEW),
        "an undetermined item is not summarised as complete: {}",
        show(&r)
    );
}

#[test]
fn run_next_still_offers_the_independent_item_and_not_the_undetermined_or_its_dependent() {
    let fx = fixture(&spec());
    let r = fx.fde(&["run", "next"]);
    assert_eq!(code(&r), Some(0), "run next continues: {}", show(&r));
    let v: Value = serde_json::from_str(stdout(&r).trim())
        .unwrap_or_else(|e| panic!("one JSON object ({e}): {}", show(&r)));
    let mut offered: Vec<String> = ["red", "green"]
        .iter()
        .flat_map(|k| v["parallel"][*k].as_array().cloned().unwrap_or_default())
        .map(|x| x.as_str().unwrap().to_string())
        .collect();
    offered.sort();
    assert_eq!(
        offered,
        vec!["R3"],
        "R3 is independent and unstarted; R1 is done, R2 undetermined, R4 depends on R2: {v}"
    );
}

#[test]
fn deliver_refuses_with_an_undetermined_item_and_writes_nothing() {
    let fx = fixture(&two_req_spec());
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ne!(code(&o), Some(0), "deliver must refuse: {}", show(&o));
    assert_empty_dir(&od.path, "undetermined item");
}

#[test]
fn if_a_review_entry_is_recorded_it_names_the_undetermined_item_and_the_reason() {
    let fx = fixture(&two_req_spec());
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let _ = fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())]);
    let od = out_dir();
    let _ = fx.deliver_with(&fx.root, &[], &od.path, &[("PATH", &ow.path_env())]);
    for e in ow.entries("fde-deliver") {
        let t = e.text();
        assert!(t.contains("R2"), "the entry names the item: {t}");
        assert!(
            t.contains("undetermined"),
            "the entry says undetermined: {t}"
        );
    }
}
