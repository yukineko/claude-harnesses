// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R8 of spec fde-delegate-all (second half): `[[requirement]]` gains an
//! optional `depends_on = [ids]`; `fde run next` offers a requirement only when
//! nothing it depends on is unfinished. Run:
//! `cargo test -p fde --features test-grant-dir --test depends_on`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! "Offered" = listed under `parallel.red` or `parallel.green` of the
//! `fde run next` JSON (the existing list of requirements a worker may take).
//! Fixture: a human-ratified target, the ledger written directly.
//!
//! Not asserted here: dependency cycles (the spec is silent); the
//! undetermined-dependency case, which lives in undetermined_continues.rs.

mod common;
mod deliver_support;

use common::{code, show, stdout, Engagement};
use deliver_support::*;
use serde_json::Value;

/// `deps` = (requirement id, ids it depends on); an empty slice omits the key.
fn spec_with_deps(reqs: &[(&str, &[&str])]) -> String {
    let mut s = String::from("[spec]\nid = \"deps-fixture\"\ntitle = \"deps fixture\"\n");
    for (id, deps) in reqs {
        s.push_str(&format!(
            "\n[[requirement]]\nid = \"{id}\"\nstatement = \"requirement {id}\"\nacceptance = [\"{id} acceptance\"]\n"
        ));
        if !deps.is_empty() {
            let items: Vec<String> = deps.iter().map(|d| format!("\"{d}\"")).collect();
            s.push_str(&format!("depends_on = [{}]\n", items.join(", ")));
        }
    }
    s
}

fn next_json(fx: &Fx) -> Value {
    let r = fx.fde(&["run", "next"]);
    assert_eq!(code(&r), Some(0), "run next 0: {}", show(&r));
    serde_json::from_str(stdout(&r).trim())
        .unwrap_or_else(|e| panic!("run next prints one JSON object ({e}): {}", show(&r)))
}

fn ids(v: &Value, list: &str) -> Vec<String> {
    v["parallel"][list]
        .as_array()
        .unwrap_or_else(|| panic!("parallel.{list} is an array in {v}"))
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

fn offered(v: &Value) -> Vec<String> {
    let mut o = ids(v, "red");
    o.extend(ids(v, "green"));
    o.sort();
    o
}

#[test]
fn without_depends_on_both_requirements_are_offered_together() {
    let fx = Fx::human(&spec_with_deps(&[("R1", &[]), ("R2", &[])]));
    let v = next_json(&fx);
    assert_eq!(offered(&v), vec!["R1", "R2"], "independent by default: {v}");
}

#[test]
fn a_dependent_requirement_is_not_offered_while_its_dependency_has_no_red() {
    let fx = Fx::human(&spec_with_deps(&[("R1", &[]), ("R2", &["R1"])]));
    let v = next_json(&fx);
    assert_eq!(offered(&v), vec!["R1"], "R2 waits for R1: {v}");
}

#[test]
fn a_dependent_requirement_is_not_offered_while_its_dependency_is_red_not_green() {
    let fx = Fx::human(&spec_with_deps(&[("R1", &[]), ("R2", &["R1"])]));
    fx.append(&[red("R1", "cmd one")]);
    let v = next_json(&fx);
    assert_eq!(offered(&v), vec!["R1"], "R1 is RED, R2 still waits: {v}");
}

#[test]
fn a_dependent_requirement_is_offered_after_its_dependency_is_green() {
    let fx = Fx::human(&spec_with_deps(&[("R1", &[]), ("R2", &["R1"])]));
    fx.append(&[red("R1", "cmd one"), green("R1", "cmd one")]);
    let v = next_json(&fx);
    assert_eq!(offered(&v), vec!["R2"], "R1 GREEN releases R2: {v}");
}

#[test]
fn an_unknown_id_in_depends_on_makes_the_spec_invalid() {
    let e = Engagement::new(&[("R1", "x")]);
    e.begin();
    std::fs::write(&e.spec, spec_with_deps(&[("R1", &[]), ("R2", &["R9"])])).unwrap();
    let out = e.fde(&["ratify", "--spec", e.spec_str()]);
    assert_ne!(
        code(&out),
        Some(0),
        "a spec whose depends_on names an unknown id must not ratify: {}",
        show(&out)
    );
    let st = e.fde(&["status"]);
    assert_ne!(
        code(&st),
        Some(0),
        "and the target stays unratified: {}",
        show(&st)
    );
}

#[test]
fn an_old_spec_without_depends_on_stays_valid() {
    // Control, passes today and must keep passing (A22: additive schema).
    let fx = Fx::human(&std_spec());
    let v = next_json(&fx);
    assert_eq!(offered(&v), vec!["R1", "R2"], "old specs unchanged: {v}");
}
