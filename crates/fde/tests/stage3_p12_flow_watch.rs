// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 3 piece 12 (DESIGN-fde-stage3-flow-integration, D-5): `flow-watch`
//! moves from `crates/flow/bin/` to `crates/fde/bin/` (name kept). The flow
//! copy stays until piece 14, so both exist after this piece.
//!
//! Observable claims:
//!   1. `crates/fde/bin/flow-watch` exists and is 100755 in the git index
//!      (a 100644 launcher is Permission denied in the shipped plugin).
//!   2. For argument-error smoke cases both copies exit identically
//!      (deprecated `--condukt-state` -> 2, missing required args -> 2,
//!      `--poll-secs 0` -> 2, `--help` -> 0). The cases are chosen so that
//!      no condukt/backlog is needed: they die in argument parsing.
//!   3. fde's README / skill mention flow-watch's new location.
//!
//! NOT proven: the watch loop itself (scripts/test_flow_watch.py exercises
//! the flow copy against fake condukt; it is not ported here), byte equality
//! of the two scripts beyond these exit codes, or that rollout ships the file.
//!
//! Written by an independent test author (CLAUDE.md §2(a)).
//! Run: `cargo test -p fde --test stage3_p12_flow_watch`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn fde_copy() -> PathBuf {
    repo_root().join("crates/fde/bin/flow-watch")
}

fn flow_copy() -> PathBuf {
    repo_root().join("crates/flow/bin/flow-watch")
}

fn run(bin: &Path, args: &[&str]) -> Output {
    Command::new(bin)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("cannot execute {}: {e}", bin.display()))
}

fn show(o: &Output) -> String {
    format!(
        "code={:?} stdout={:?} stderr={:?}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[test]
fn fde_flow_watch_is_100755_in_git_index() {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root())
        .args(["ls-files", "-s", "--", "crates/fde/bin/flow-watch"])
        .output()
        .expect("git ls-files");
    assert!(out.status.success(), "git ls-files failed: {}", show(&out));
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(
        text.starts_with("100755 "),
        "crates/fde/bin/flow-watch must be tracked with mode 100755, got {text:?}"
    );
}

#[test]
fn condukt_state_flag_exits_2_on_both_copies() {
    for bin in [flow_copy(), fde_copy()] {
        assert!(bin.exists(), "{} must exist", bin.display());
        let o = run(
            &bin,
            &[
                "--session",
                "s",
                "--project",
                "/nonexistent",
                "--condukt-state",
                "x",
            ],
        );
        assert_eq!(o.status.code(), Some(2), "{}: {}", bin.display(), show(&o));
    }
}

#[test]
fn missing_required_args_exit_identically() {
    let a = run(&flow_copy(), &[]);
    assert_eq!(a.status.code(), Some(2), "flow copy: {}", show(&a));
    let b = run(&fde_copy(), &[]);
    assert_eq!(b.status.code(), a.status.code(), "fde copy: {}", show(&b));
}

#[test]
fn non_positive_interval_exits_2_on_both_copies() {
    for bin in [flow_copy(), fde_copy()] {
        assert!(bin.exists(), "{} must exist", bin.display());
        let o = run(
            &bin,
            &[
                "--session",
                "s",
                "--project",
                "/nonexistent",
                "--poll-secs",
                "0",
            ],
        );
        assert_eq!(o.status.code(), Some(2), "{}: {}", bin.display(), show(&o));
    }
}

#[test]
fn help_exits_identically() {
    let a = run(&flow_copy(), &["--help"]);
    assert_eq!(a.status.code(), Some(0), "flow copy: {}", show(&a));
    let b = run(&fde_copy(), &["--help"]);
    assert_eq!(b.status.code(), Some(0), "fde copy: {}", show(&b));
}

#[test]
fn fde_docs_mention_flow_watch_location() {
    let base = repo_root().join("crates/fde");
    let mut hit = false;
    for rel in ["README.md", "README.ja.md", "skills/fde/SKILL.md"] {
        let text = fs::read_to_string(base.join(rel)).unwrap_or_default();
        if text.contains("flow-watch") {
            hit = true;
        }
    }
    assert!(
        hit,
        "fde README.md / README.ja.md / skills/fde/SKILL.md must mention flow-watch"
    );
}
