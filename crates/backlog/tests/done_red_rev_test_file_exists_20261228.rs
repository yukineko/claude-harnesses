//! `backlog done --test CMD --red-rev REV` must refuse when the test file CMD
//! names does not exist at REV (backlog 3dbd3ee7).
//!
//! User ruling 2026-12-28 (AskUserQuestion, choice 「検査を足す (Recommended)」):
//! the claimed pre-fix revision must contain the test the CMD runs, checked
//! with `git ls-tree`. RED is still NOT executed (the 2026-11-08 ruling in
//! `done_red_abolished.rs` stays): this is a static existence check only.
//! Motivating case: `--red-rev e6d77ed5b` was accepted for
//! `cargo test -p blastguard --test c_procsub_static_resolution_adversarial_20261228`
//! although that test file was created after e6d77ed5b, so the "RED rev" could
//! not possibly have observed the test fail (or run at all).
//!
//! Written by an independent test writer (CLAUDE.md §2(a)).
//!
//! HOW THE TEST FILE IS IDENTIFIED FROM CMD (the choice this file pins):
//!   * `bash|sh <script>`: the script path itself, repo-relative.
//!   * `cargo test ... --test NAME ...` (also `--test=NAME`): the integration
//!     target file `<dir>/tests/NAME.rs` or `<dir>/tests/NAME/main.rs` for ANY
//!     `<dir>` (the crate dir is not derived from `-p`; either layout at REV
//!     satisfies the check).
//!   * A CMD whose file CANNOT be identified (`cargo test -p X some_filter`,
//!     `--lib`, `--workspace` ...) is REFUSED, fail-closed per CLAUDE.md §3:
//!     "cannot determine" is not "exists". The refusal must tell the caller to
//!     name an integration target with `--test NAME`. Cost accepted knowingly:
//!     unit-test-only closes (`--lib`) are no longer closable via `done --test`.
//!     (pytest is not pinned here; it is the implementer's call, but must follow
//!     the same rule: identified-and-missing or unidentified => refuse.)
//!
//! Contract under test, every refusal being exit != 0 with the store
//! byte-identical (nothing recorded):
//!   1. script added after REV => refused.
//!   2. cargo `--test NAME` whose tests/NAME.rs is added after REV => refused.
//!   3. cargo CMD with no identifiable test file => refused.
//!   4. CONTROL: cargo `--test NAME` file present at REV => accepted as today.

mod common;
use common::*;

/// The fixture's fake `cargo` (see `common::FAKE_CARGO`) reports GREEN when the
/// committed `marker` file says `fixed`, whatever the CMD names, so these tests
/// isolate the NEW check: only the existence of the named test file at REV
/// decides. Returns the commit holding `marker` and a crate skeleton.
fn cargo_base(f: &Fixture) -> String {
    f.write("marker", "fixed");
    f.write("crates/foo/src/lib.rs", "pub fn one() -> u32 { 1 }\n");
    f.commit_paths(&["marker", "crates/foo/src/lib.rs"], "cargo base")
}

fn add_cargo_test(f: &Fixture, name: &str) -> String {
    let rel = format!("crates/foo/tests/{name}.rs");
    f.write(&rel, "#[test]\nfn it_works() {}\n");
    f.commit_paths(&[rel.as_str()], "add the test")
}

#[test]
fn script_added_after_rev_is_refused() {
    let f = Fixture::new("rtf-script");
    f.write("README", "r\n");
    let rev = f.commit_paths(&["README"], "base: no test script yet");
    f.write_script("tests/late.sh", "echo '1 passed'");
    let head = f.commit_paths(&["tests/late.sh"], "add the test script");
    assert_ne!(rev, head);
    let id = f.add("t");
    let before = f.store_bytes();
    let o = f.run(&[
        "done",
        &id,
        "--test",
        "bash tests/late.sh",
        "--red-rev",
        &rev,
    ]);
    assert_refused_unchanged(&f, &id, "pending", &o, "script absent at REV");
    assert_eq!(before, f.store_bytes(), "store must be byte-identical");
}

#[test]
fn cargo_test_target_added_after_rev_is_refused() {
    let f = Fixture::new("rtf-cargo-late");
    let rev = cargo_base(&f);
    let head = add_cargo_test(&f, "late_target");
    assert_ne!(rev, head);
    let id = f.add("t");
    let before = f.store_bytes();
    let o = f.run(&[
        "done",
        &id,
        "--test",
        "cargo test -p foo --test late_target",
        "--red-rev",
        &rev,
    ]);
    assert_refused_unchanged(&f, &id, "pending", &o, "tests/late_target.rs absent at REV");
    assert_eq!(before, f.store_bytes(), "store must be byte-identical");
}

#[test]
fn cargo_cmd_without_identifiable_test_file_is_refused() {
    let f = Fixture::new("rtf-cargo-unident");
    let rev = cargo_base(&f);
    add_cargo_test(&f, "present");
    let id = f.add("t");
    let before = f.store_bytes();
    let o = f.run(&[
        "done",
        &id,
        "--test",
        "cargo test -p foo it_works",
        "--red-rev",
        &rev,
    ]);
    assert_refused_unchanged(
        &f,
        &id,
        "pending",
        &o,
        "no `--test NAME`: file unidentifiable",
    );
    assert!(
        o.both().contains("--test"),
        "the refusal must tell the caller to name a target with `--test NAME`: {}",
        o.both()
    );
    assert_eq!(before, f.store_bytes(), "store must be byte-identical");
}

#[test]
fn control_cargo_test_target_present_at_rev_is_accepted() {
    let f = Fixture::new("rtf-cargo-ok");
    let rev = add_cargo_base_and_test(&f);
    // HEAD moves on so REV != HEAD, as in a real fix.
    f.write("NOTE", "n\n");
    let head = f.commit_paths(&["NOTE"], "later commit");
    assert_ne!(rev, head);
    let id = f.add("t");
    let o = f.run(&[
        "done",
        &id,
        "--test",
        "cargo test -p foo --test present",
        "--red-rev",
        &rev,
    ]);
    assert_eq!(
        o.code,
        0,
        "test file present at REV must still be accepted: {}",
        o.both()
    );
    assert_eq!(f.status(&id), "done");
}

fn add_cargo_base_and_test(f: &Fixture) -> String {
    cargo_base(f);
    add_cargo_test(f, "present")
}
