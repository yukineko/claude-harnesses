#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 7f5e10e5 (RED): the top candidate's repro was filed on another
//! machine and its test file never arrived here, so the re-run is undetermined
//! (cargo exit 101, no `test result: FAILED`). `next --claim` then REFUSES the
//! whole queue instead of skipping that one row and claiming the next.
//!
//! Proves: the undetermined row is not claimed or closed, the next claimable
//! row is handed out, and the skipped id is printed. Does not prove: the exact
//! wording of the reason, or a sole undetermined candidate (which must still
//! refuse; see `audit_b6_claim_refuses_undetermined_repro.rs`).

mod common;

use common::Fixture;

/// Fake `cargo`: RED when the test target's file exists, else the error cargo
/// prints for a missing `--test` target.
const CARGO: &str = r#"#!/bin/bash
if [ -f tests/elsewhere.rs ]; then
  echo "running 1 test"; echo "test t ... FAILED"
  echo "test result: FAILED. 0 passed; 1 failed; 0 ignored"; exit 101
fi
echo 'error: no test target named `elsewhere` in default-run packages' >&2
exit 101
"#;

#[test]
#[ignore = "backlog 7f5e10e5: RED until fixed"]
fn next_claim_skips_undetermined_candidate_and_claims_the_next() {
    let f = Fixture::new("b7f5e10e5");
    f.write_exec_shim("cargo", CARGO);
    f.write(
        "tests/elsewhere.rs",
        "#[test]\n#[ignore = \"backlog RED\"]\nfn t() {}\n",
    );
    f.write_script("tests/here.sh", "echo 'bug present'; exit 1");
    f.commit_paths(&["tests/elsewhere.rs", "tests/here.sh"], "add repros");

    let p = f.project();
    let add = |title: &str, tag: &str, cmd: &str| {
        let o = f.run(&[
            "add",
            "--title",
            title,
            "--project",
            &p,
            "--tag",
            tag,
            "--repro-test",
            cmd,
        ]);
        assert_eq!(o.code, 0, "control: add must file {title}: {}", o.both());
        common::parse_added(&o.stdout)
    };
    let gone = add(
        "filed on another machine",
        "p1",
        "cargo test -p x --test elsewhere",
    );
    // `add` wrote the id back into the test file; commit it before the next add.
    f.commit_paths(&["tests/elsewhere.rs"], "record the id");
    let next = add("claimable here", "p2", "bash tests/here.sh");

    std::fs::remove_file(f.repo.join("tests/elsewhere.rs")).unwrap();
    f.commit_paths(&["tests/elsewhere.rs"], "the test never arrived here");

    let c = f.run(&["next", "--claim"]);
    assert_eq!(
        c.code,
        0,
        "one undetermined candidate must not refuse the whole queue: {}",
        c.both()
    );
    assert!(
        c.stdout.contains(&next),
        "the next claimable row {next} must be handed out: {}",
        c.both()
    );
    assert!(
        c.stderr.contains(&gone),
        "the reason for skipping {gone} must be printed: {}",
        c.both()
    );
    assert_eq!(f.status(&gone), "pending", "{}", c.both());
    let claimed = f.run(&["list", "--status", "claimed"]);
    assert!(
        !claimed.both().contains(&gone),
        "{gone} must not be claimed: {}",
        claimed.both()
    );
}
