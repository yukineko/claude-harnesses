// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 15fb8900, user ruling 2026-12-12: same git repo worktrees are one project.
//! A target registered from inside linked worktree W (registered_from = W) must
//! let a plain `fde forget <target>` (final confirmation done) through when the
//! hook cwd is the main checkout R or a sibling linked worktree of the same repo
//! (same git common dir). A different repo stays OtherProject (deny); a cwd git
//! cannot answer for (non-git) stays deny.
//!
//! Run: `cargo test -p fde --test backlog_15fb8900_same_repo_worktree`.
//! Fixtures as tests/backlog_20261212_gate_forget_worktree_and_text.rs.

mod common;
mod deliver_support;
mod forget2_support;

use std::path::PathBuf;

use common::{git, TempPlace, TempRepo};
use forget2_support::*;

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

fn cmd(fx: &deliver_support::Fx) -> String {
    format!("fde forget {}", fx.root.display())
}

#[test]
fn same_repo_main_checkout_cwd_is_allowed() {
    let fx = done();
    let r = main_tree_of(&fx);
    assert_allowed(
        &bash(&fx, &fx.root, &cmd(&fx)),
        "premise: done, cwd inside W",
    );
    assert_allowed(
        &bash(&fx, &r, &cmd(&fx)),
        "done, cwd = main checkout of the same repo",
    );
}

#[test]
fn same_repo_sibling_linked_worktree_cwd_is_allowed() {
    let fx = done();
    let holder = TempPlace::new("fde-sib-");
    let sib = holder.path.join("sib");
    git(
        &fx.root,
        &[
            "worktree",
            "add",
            "-b",
            "sib-15fb8900",
            sib.to_str().unwrap(),
        ],
    );
    let sib = sib.canonicalize().unwrap();
    assert_allowed(
        &bash(&fx, &fx.root, &cmd(&fx)),
        "premise: done, cwd inside W",
    );
    assert_allowed(
        &bash(&fx, &sib, &cmd(&fx)),
        "done, cwd = sibling linked worktree",
    );
}

#[test]
fn control_unrelated_git_repo_cwd_is_denied() {
    let fx = done();
    let o = TempRepo::new();
    assert_allowed(
        &bash(&fx, &fx.root, &cmd(&fx)),
        "premise: done, cwd inside W",
    );
    assert_denied(&bash(&fx, &o.root, &cmd(&fx)), "unrelated repo cwd");
}

#[test]
fn control_non_git_cwd_is_denied() {
    let fx = done();
    let d = TempPlace::new("fde-nongit-");
    let p = d.path.canonicalize().unwrap();
    assert_allowed(
        &bash(&fx, &fx.root, &cmd(&fx)),
        "premise: done, cwd inside W",
    );
    assert_denied(&bash(&fx, &p, &cmd(&fx)), "non-git cwd");
}
