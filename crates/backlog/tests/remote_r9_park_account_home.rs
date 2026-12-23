#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Follow-up to review db30 G1: `backlog ask apply-signed` now reads the ask
//! store from the ACCOUNT home, but `backlog ask park` still writes it under
//! `$HOME` (`ask::asks_dir` -> `config::base_dir("backlog")`). When `$HOME` is
//! not the account home (a sandboxed profile, the F2 scenario) the question is
//! parked where the remote-answer path never looks, so the human's signed
//! answer is refused as "ask not found": a liveness hole, fail-closed.
//!
//! Decision recorded as an unverified judgment (reversible, CLAUDE.md 2): the
//! only consistent fix is that park writes where apply reads, i.e. under the
//! account home (under feature `test-grant-dir`, `FDE_TEST_GRANT_HOME`).
//! Reading both would let the model-controlled `$HOME` feed the apply path,
//! which G1 closed. If the human prefers another resolution, retire this test.
//!
//! Everything runs under the Fixture's temp dirs; the account home here is a
//! sub-directory of the fixture, so the real home is never touched.
//!
//! Does not prove: the claim ledger's location, or `backlog next`'s ask reads.

mod common;

use std::path::{Path, PathBuf};

use common::Fixture;

const S1: &str = "sess-parker-1111";
const QUESTION: &str = "Allow the push? [push-grant https://example.invalid/r.git refs/heads/main cccccccccccccccccccccccccccccccccccccccc]";

fn json_files_under(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd {
        let p = e.unwrap().path();
        if p.is_dir() {
            json_files_under(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

fn records_under(root: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    json_files_under(&root.join(".backlog").join("asks"), &mut v);
    v
}

#[test]
fn park_writes_the_ask_under_the_account_home_not_dollar_home() {
    let f = Fixture::new("r9-park-acct");
    let acct = f.home.join("acct-home");
    std::fs::create_dir_all(&acct).unwrap();
    let acct_s = acct.to_str().unwrap().to_owned();
    let id = f.add("task needing a human");

    let claim = f.run_env(
        &["next", "--claim"],
        &[
            ("CLAUDE_CODE_SESSION_ID", S1),
            ("FDE_TEST_GRANT_HOME", &acct_s),
        ],
    );
    assert_eq!(claim.code, 0, "premise: claim succeeds: {}", claim.both());

    let qf = f.home.join("question.txt");
    std::fs::write(&qf, QUESTION).unwrap();
    let o = f.run_env(
        &[
            "ask",
            "park",
            "--task",
            &id,
            "--question-file",
            qf.to_str().unwrap(),
        ],
        &[
            ("CLAUDE_CODE_SESSION_ID", S1),
            ("FDE_TEST_GRANT_HOME", &acct_s),
        ],
    );
    assert_eq!(o.code, 0, "park must succeed: {}", o.both());

    assert_eq!(
        records_under(&acct).len(),
        1,
        "the open ask must be where apply-signed reads it (account home)"
    );
    assert!(
        records_under(&f.home).is_empty(),
        "nothing parked under the model-controlled $HOME: {:?}",
        records_under(&f.home)
    );
}
