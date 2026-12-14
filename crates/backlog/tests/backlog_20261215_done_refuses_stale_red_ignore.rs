//! `backlog done ID` must refuse while a test file under the repo's
//! `crates/*/tests` or `scripts/` still carries an `#[ignore` attribute whose
//! reason names this id as `RED(<id>)` or `RED: <id>`. Observed 3 times on
//! 2026-12-15: done succeeded and the fix's proof stayed skipped by the normal
//! suite. Unreadable / unscannable => refuse (CLAUDE.md §3).
//!
//! Written by the test author only (CLAUDE.md §2(a)); not the implementer.
mod common;
use common::*;

const FP: &str = "bash tests/check.sh";

/// Repo with a passing check script (the REV commit) and an id. Returns
/// (rev, id).
fn setup(f: &Fixture) -> (String, String) {
    f.write_script("tests/check.sh", "echo '1 passed'");
    let rev = f.commit_paths(&["tests/check.sh"], "test");
    let id = f.add("t");
    (rev, id)
}

fn plant_ignore(f: &Fixture, rel: &str, reason: &str) {
    let body = format!("#[test]\n#[ignore = \"{reason}\"]\nfn repro() {{ assert!(true); }}\n");
    f.write(rel, &body);
    f.commit_paths(&[rel], "plant ignore");
}

#[test]
#[ignore = "RED(339488f5): done accepts a stale RED ignore"]
fn done_refuses_while_red_paren_ignore_remains() {
    let f = Fixture::new("stale-red-paren");
    let (rev, id) = setup(&f);
    plant_ignore(
        &f,
        "crates/demo/tests/repro.rs",
        &format!("RED({id}) fix not yet landed"),
    );
    let before = f.store_bytes();
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_refused_unchanged(&f, &id, "pending", &o, "stale RED(<id>) ignore");
    assert_eq!(before, f.store_bytes(), "nothing may be written");
    assert!(
        o.both().contains("ignore"),
        "refusal must name the ignore: {}",
        o.both()
    );
}

#[test]
#[ignore = "RED(339488f5): done accepts a stale RED ignore"]
fn done_refuses_while_red_colon_ignore_remains_under_scripts() {
    let f = Fixture::new("stale-red-colon");
    let (rev, id) = setup(&f);
    plant_ignore(
        &f,
        "scripts/repro_case.rs",
        &format!("RED: {id} still skipped"),
    );
    let before = f.store_bytes();
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_refused_unchanged(&f, &id, "pending", &o, "stale RED: <id> ignore");
    assert_eq!(before, f.store_bytes(), "nothing may be written");
}

#[test]
fn control_done_succeeds_without_the_attribute() {
    let f = Fixture::new("stale-red-control");
    let (rev, id) = setup(&f);
    f.write("crates/demo/tests/repro.rs", "#[test]\nfn repro() {}\n");
    f.commit_paths(&["crates/demo/tests/repro.rs"], "plain test");
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.status(&id), "done");
}

#[test]
fn another_ids_red_ignore_does_not_block() {
    let f = Fixture::new("stale-red-other");
    let (rev, id) = setup(&f);
    plant_ignore(
        &f,
        "crates/demo/tests/repro.rs",
        "RED(deadbeef) someone else's pending item",
    );
    let o = f.run(&["done", &id, "--test", FP, "--red-rev", &rev]);
    assert_eq!(o.code, 0, "{}", o.both());
    assert_eq!(f.status(&id), "done");
}
