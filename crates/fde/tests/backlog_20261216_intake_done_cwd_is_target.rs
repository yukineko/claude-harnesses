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

use stage3_p8_support::Stub;

/// Replace the stub with one that also logs `pwd` per call into `pwd.log`
/// (one line per call, in call order, same order as `argv.log` entries).
#[allow(dead_code)] // its only caller was removed; see backlog_20261219_intake_done_store_worktree.rs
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
