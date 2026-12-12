// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 2026-12-12, two gate defects around `fde forget`. Run:
//! `cargo test -p fde --test backlog_20261212_gate_forget_worktree_and_text`.
//!
//! Style of tests/forget2_accepted.rs: `deliver_support::Fx::delegated` (the
//! target root is a linked worktree W of a main repo R, registered from inside
//! W), ledger written directly, acceptance through the real `ask-record` hook.
//! `fde evidence` is never called. Both tests assert the EXPECTED behaviour and
//! FAIL today.

mod common;
mod deliver_support;
mod forget2_support;

use std::path::PathBuf;

use common::{git, TempRepo};
use forget2_support::*;

/// R = the main working tree of the repo that W (`fx.root`) is a linked
/// worktree of, found from the shared git common dir.
fn main_tree_of(fx: &deliver_support::Fx) -> PathBuf {
    let common_dir = git(
        &fx.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let common_dir = PathBuf::from(common_dir.trim()).canonicalize().unwrap();
    assert!(
        !fx.root.join(".git").is_dir(),
        "premise: the target root is a linked worktree, not a main tree"
    );
    common_dir.parent().unwrap().to_path_buf()
}

/// Item 2 (needs-ruling). The registration was made from inside the linked
/// worktree W, so `registered_from` = W. The session's cwd cannot stay inside
/// W (it is outside the session's working dirs), so the accepted plain forget
/// is only reachable from R, the main tree of the same repo, and the gate
/// answers "another project".
///
/// Option A (asserted here): same git common dir = same project, so R and W
/// are one project and the 済 route is usable from R.
/// Option B: keep per-toplevel projects and document that the 済 route needs
/// cwd inside W (then this test is re-anchored to the deny and the Ask route
/// is the documented way for a W outside the session's dirs).
#[test]
#[ignore = "RED(15fb8900): gate says another project from R for a W-registered target"]
fn accepted_forget_from_the_main_tree_of_the_same_repo_is_allowed() {
    let fx = done();
    let r = main_tree_of(&fx);
    let cmd = format!("fde forget {}", fx.root.display());
    // Premise: from inside W the accepted forget is allowed.
    assert_allowed(&bash(&fx, &fx.root, &cmd), "premise: 済, cwd inside W");
    // Expected once fixed: same git common dir = same project.
    assert_allowed(
        &bash(&fx, &r, &cmd),
        "済, cwd = main working tree R of the same repo as the target worktree W",
    );
}

/// Item 3. `fde forget` as TEXT (heredoc body, quoted string) is not an
/// `fde forget` invocation. The cwd is another project so the write of
/// notes.md is not itself gated; the pending target keeps a plain forget
/// denied, which is what the text must not trigger.
#[test]
#[ignore = "RED(ce2260d7): fde forget as text is denied as an invocation"]
fn fde_forget_inside_a_heredoc_body_or_a_quoted_string_is_not_an_invocation() {
    let fx = pending();
    let o = TempRepo::new();
    // Premise: a real plain forget is denied here (no acceptance).
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "premise: real invocation",
    );
    assert_allowed(
        &bash(
            &fx,
            &o.root,
            "cat > notes.md <<'EOF'\nrun fde forget later\nEOF",
        ),
        "heredoc body mentioning fde forget",
    );
    assert_allowed(
        &bash(&fx, &o.root, "echo \"run fde forget later\""),
        "double-quoted string mentioning fde forget",
    );
    assert_allowed(
        &bash(&fx, &o.root, "echo 'run fde forget later'"),
        "single-quoted string mentioning fde forget",
    );
}
