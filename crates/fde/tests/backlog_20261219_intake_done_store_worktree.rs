// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `fde intake done` runs `backlog done` with cwd = `link.backlog_dir` (the cwd recorded at
//! intake). When intake ran in a repo's PRIMARY working tree and the target is a LINKED
//! worktree of that same repo, backlog refuses to write the store in the primary tree (it only
//! receives merges) and `intake done` exits 2. Decided design (reversible, a judgment):
//!
//! - Case A: `backlog_dir` is a primary working tree and the target root is a linked worktree
//!   with the same git common dir: `backlog done` must run with cwd = target root.
//! - Case B: otherwise (incl. an external target in a different repo, whose store has no such
//!   task): `backlog done` keeps cwd = `backlog_dir`.
//!
//! This supersedes the ignored `backlog_20261216_intake_done_cwd_is_target.rs` test, which
//! pinned the reverted "cwd = target root unconditionally" behaviour.
//!
//! DOES NOT PROVE: the real `backlog done` refusal (the stub never refuses), only the cwd that
//! decides it; nor any case where the intake cwd is a linked worktree, a non-repo directory, or
//! a subdirectory of the primary tree; nor that the `next --claim` call's cwd is unchanged.
//! Run: `cargo test -p fde --test backlog_20261219_intake_done_store_worktree -- --include-ignored`.

mod common;
mod stage3_p8_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use common::{code, git, show, Engagement, TempRepo};
use stage3_p8_support::{run, typed_engagement, Stub, TASK};

/// Replace the stub with one that also logs `pwd` per call into `pwd.log`.
fn log_cwd(s: &Stub) {
    let script = format!(
        r#"#!/bin/sh
d="{d}"
printf '%s %s\n' "$1" "$(pwd -P)" >> "$d/pwd.log"
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
echo "--" >> "$d/argv.log"
sub="$1"
if [ "$sub" = "next" ] && [ -f "$d/next.claimed" ]; then
  cat "$d/next.claimed" >> "$d/claimed.log"
fi
if [ -f "$d/$sub.out" ]; then cat "$d/$sub.out"; fi
rc=0
if [ -f "$d/$sub.rc" ]; then rc=$(cat "$d/$sub.rc"); fi
exit "$rc"
"#,
        d = s.dir.display()
    );
    let bin = s.dir.join("backlog");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Run intake from `intake_cwd` for `target`, finish RED->GREEN with fde run in `target`, run
/// `intake done` from `intake_cwd`, and return the cwd the stub saw for `backlog done`.
fn done_cwd(e: &Engagement, intake_cwd: &Path, target: &Path) -> PathBuf {
    let s = Stub::new();
    s.next_returns(TASK);
    s.with_empty_tags();
    log_cwd(&s);
    let target_s = target.to_str().unwrap().to_owned();

    let out = run(
        &s,
        true,
        intake_cwd,
        &e.state.path,
        &["intake", &target_s, "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(code(&out), Some(0), "fixture intake: {}", show(&out));
    let out = e.fde_in(target, &["ratify", "--spec", e.spec_str()]);
    assert_eq!(code(&out), Some(0), "ratify: {}", show(&out));

    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let red = e.fde_in(target, &["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&red), Some(0), "RED: {}", show(&red));
    fs::write(&flag, "").unwrap();
    let green = e.fde_in(target, &["evidence", "green", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(code(&green), Some(0), "GREEN: {}", show(&green));

    let out = run(
        &s,
        true,
        intake_cwd,
        &e.state.path,
        &["intake", "done", &target_s],
    );
    assert_eq!(code(&out), Some(0), "intake done: {}", show(&out));

    let log = fs::read_to_string(s.dir.join("pwd.log")).unwrap();
    let cwds: Vec<PathBuf> = log
        .lines()
        .filter_map(|l| l.strip_prefix("done "))
        .map(PathBuf::from)
        .collect();
    assert_eq!(cwds.len(), 1, "one `backlog done` call; log:\n{log}");
    cwds[0].clone()
}

#[test]
#[ignore = "RED(02a0a3a8):`fde intake done` runs `backlog done` in the primary tree recorded at intake even when the target is a linked worktree of the same repo"]
fn intake_done_runs_in_linked_worktree_target_when_intake_cwd_is_primary() {
    let e = typed_engagement(&[("R1", "the fixture does one thing")]);
    let primary = e.root().to_path_buf();
    let wt_parent = common::TempPlace::new("fde-store-wt-");
    let wt = wt_parent.path.canonicalize().unwrap().join("linked");
    git(
        &primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "linked",
            wt.to_str().unwrap(),
        ],
    );
    let wt = wt.canonicalize().unwrap();

    let got = done_cwd(&e, &primary, &wt);
    assert_eq!(
        got,
        wt,
        "target is a linked worktree of the intake repo's primary tree: `backlog done` must run \
         in the target root, not in the primary tree {}",
        primary.display()
    );
}

#[test]
fn intake_done_keeps_intake_cwd_for_external_target_repo() {
    let e = typed_engagement(&[("R1", "the fixture does one thing")]);
    let target = e.root().to_path_buf();
    let x = TempRepo::new();
    let x_root = x.root.canonicalize().unwrap();

    let got = done_cwd(&e, &x_root, &target);
    assert_eq!(
        got,
        x_root,
        "target is in an unrelated repo: `backlog done` must keep the intake cwd (its store holds \
         the task), not the target root {}",
        target.display()
    );
}
