// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want dbf69054, master design decision (fail-closed): the gate enumerates the targets of ALL
//! scopes under the state dir, not only the cwd's. A write into repo A's unratified target from a
//! session whose cwd is repo B must still be denied.
//!
//! Does not prove: what the gate decides for a write into a repo-B target (covered by the other
//! gate tests), or an unreadable scope directory (Undetermined -> deny).
//! Run: `cargo test -p fde --test scoped_state_cross_repo_gate_dbf69054_impl_20261223`

mod common;

use common::{code, pretooluse_payload, run_gate, show, Engagement, TempRepo};
use serde_json::json;

const REQS: &[(&str, &str)] = &[("R1", "the fixture does one thing")];

#[test]
fn write_into_other_repos_unratified_target_is_denied_from_a_different_cwd() {
    let a = Engagement::new(REQS);
    a.begin();
    let b = TempRepo::new();
    let file = a.root().join("new-file.txt");
    let p = pretooluse_payload(
        &b.root,
        "Write",
        json!({"file_path": file.to_str().unwrap(), "content": "x"}),
    );
    let out = run_gate(&b.root, &a.state.path, p.as_bytes());
    assert_eq!(
        code(&out),
        Some(2),
        "a write into repo A's unratified target from cwd = repo B must be denied: {}",
        show(&out)
    );
}

#[test]
fn write_in_repo_b_with_no_target_is_not_blocked_by_a_unrelated_registration() {
    let a = Engagement::new(REQS);
    a.begin();
    let b = TempRepo::new();
    let file = b.root.join("note.txt");
    let p = pretooluse_payload(
        &b.root,
        "Write",
        json!({"file_path": file.to_str().unwrap(), "content": "x"}),
    );
    let out = run_gate(&b.root, &a.state.path, p.as_bytes());
    assert_ne!(
        code(&out),
        Some(2),
        "a write into an unregistered repo must not be denied: {}",
        show(&out)
    );
}
