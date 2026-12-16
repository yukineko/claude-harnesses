// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16, tags fde / backlog-integration): with the target being a
//! linked worktree (`/home/hiroyuki_nakayama/src/.harness-worktrees/fde-bg-b0828560`) and the
//! cwd being the primary working tree, `fde intake done <TARGET>` failed with
//! `backlog done ... exited 1: Error: backlog done REFUSED: .../.backlog/tasks.toml is inside
//! the primary working tree of a git repository. main's working tree only receives merges...`
//! (exit 2), while running `backlog done` directly with the target worktree as cwd succeeded.
//! Cause (src/intake.rs): `intake` records `backlog_dir = current_dir()` (the cwd at intake),
//! and `intake done` spawns `backlog done` with `current_dir(link.backlog_dir)`, not the target.
//! Expected: `backlog done` is spawned with the target root as its cwd.
//! This test drives the real binary with a stub `backlog` that logs its cwd: intake and
//! `intake done` are run from a directory OTHER than the target, with the target given as an
//! argument, and the cwd the stub saw for `done` must be the target root.
//! Run: `cargo test -p fde --test backlog_20261216_intake_done_cwd_is_target -- --ignored`.
//!
//! Does not prove: the real `backlog done` refusal (the stub never refuses), only the cwd
//! that decides it. Note the claim (`next --claim`) is deliberately run from the intake cwd
//! (see the `backlog_dir` doc comment); this test asserts only the `done` call's cwd.

mod common;
mod stage3_p8_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::{code, git, show, TempPlace};
use stage3_p8_support::{run, typed_engagement, Stub, TASK};

/// Replace the stub with one that also logs `pwd` per call into `pwd.log`
/// (one line per call, in call order, same order as `argv.log` entries).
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

#[test]
#[ignore = "RED(17f7a4db): `fde intake done` spawns `backlog done` in the cwd recorded at intake, not in the target"]
fn intake_done_runs_backlog_done_in_the_target_root() {
    let e = typed_engagement(&[("R1", "the fixture does one thing")]);
    let s = Stub::new();
    s.next_returns(TASK);
    s.with_empty_tags();
    log_cwd(&s);

    // A cwd that is not the target (stands for the primary working tree).
    let other = TempPlace::new("fde-intakecwd-other-");
    let other_dir = other.path.canonicalize().unwrap();
    let target = e.root().to_path_buf();
    let target_s = target.to_str().unwrap().to_owned();

    let out = run(
        &s,
        true,
        &other_dir,
        &e.state.path,
        &["intake", &target_s, "--task", TASK, "--spec", e.spec_str()],
    );
    assert_eq!(code(&out), Some(0), "fixture intake: {}", show(&out));
    e.ratify();

    // RED then GREEN so `fde report` is 0.
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    assert_eq!(
        code(&e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd])),
        Some(0),
        "RED"
    );
    fs::write(&flag, "").unwrap();
    assert_eq!(
        code(&e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd])),
        Some(0),
        "GREEN"
    );
    let _ = git(e.root(), &["rev-parse", "HEAD"]);

    let out = run(
        &s,
        true,
        &other_dir,
        &e.state.path,
        &["intake", "done", &target_s],
    );
    assert_eq!(code(&out), Some(0), "intake done: {}", show(&out));

    let log = fs::read_to_string(s.dir.join("pwd.log")).unwrap();
    let done_cwd: Vec<PathBuf> = log
        .lines()
        .filter_map(|l| l.strip_prefix("done "))
        .map(PathBuf::from)
        .collect();
    assert_eq!(done_cwd.len(), 1, "one `backlog done` call; log:\n{log}");
    assert_eq!(
        done_cwd[0],
        target.canonicalize().unwrap(),
        "`backlog done` must run with the target root as cwd (not the intake cwd {}); log:\n{log}",
        other_dir.display()
    );
}
