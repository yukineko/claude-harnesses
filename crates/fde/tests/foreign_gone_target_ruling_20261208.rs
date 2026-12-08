// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Ruling 2026-12-08 ("すべて外す"): a gone target that belongs to a different
//! repo than the caller is wholly irrelevant to the gate decision — including
//! a Bash that points straight at the gone target's old path (a definite Hit).
//!
//! Controls: the same call is still denied from the gone target's own repo
//! (same git common dir) and when the caller's repo cannot be determined.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must match the ruling, not edit these tests to pass.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{json, Value};

use common::{
    code, git, init_repo_at, pretooluse_payload, run_fde, run_gate, show, write_spec, TempPlace,
};

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.pointer("/hookSpecificOutput/permissionDecision")
        .and_then(|d| d.as_str())
        .map(str::to_owned)
}

fn assert_allowed(out: &Output, what: &str) {
    assert_ne!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: must be allowed: {}",
        show(out)
    );
    assert_eq!(code(out), Some(0), "{what}: allow exits 0: {}", show(out));
}

fn assert_denied(out: &Output, what: &str) {
    assert_eq!(
        decision(out).as_deref(),
        Some("deny"),
        "{what}: must be denied: {}",
        show(out)
    );
    assert_eq!(code(out), Some(2), "{what}: deny exits 2: {}", show(out));
}

struct Layout {
    state: TempPlace,
    _spec_dir: TempPlace,
    _a_place: TempPlace,
    /// Repo A: unrelated, alive; the caller.
    repo_a: PathBuf,
    b_place: TempPlace,
    /// Repo B's main checkout: alive, owns the common dir.
    repo_b: PathBuf,
    /// Root of the registered target (a linked worktree of B), deleted.
    gone_root: PathBuf,
}

impl Layout {
    /// Registers a target (a linked worktree of repo B), then deletes that
    /// worktree so the target is gone while repo B stays alive.
    fn new() -> Self {
        let b_place = TempPlace::new("fde-fg-b-");
        let repo_b = init_repo_at(&b_place.path.join("repob"));
        let gone_root = b_place.path.join("repob-wt");
        git(
            &repo_b,
            &[
                "worktree",
                "add",
                "-q",
                gone_root.to_str().unwrap(),
                "-b",
                "fg-wt",
            ],
        );
        let gone_root = gone_root.canonicalize().expect("canonicalize worktree");
        let a_place = TempPlace::new("fde-fg-a-");
        let repo_a = init_repo_at(&a_place.path.join("repoa"));
        fs::write(repo_a.join("notes.txt"), "n\n").expect("write notes.txt");
        let state = TempPlace::new("fde-fg-state-");
        let spec_dir = TempPlace::new("fde-fg-spec-");
        let spec = write_spec(&spec_dir.path, "spec.toml", "fg", &[("R1", "one")]);
        let out = run_fde(
            &gone_root,
            &state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        fs::remove_dir_all(&gone_root).expect("delete target worktree");
        let st = run_fde(
            &repo_b,
            &state.path,
            &["status", gone_root.to_str().unwrap()],
        );
        assert!(
            String::from_utf8_lossy(&st.stderr).contains("gone"),
            "fixture: target must be gone: {}",
            show(&st)
        );
        Layout {
            state,
            _spec_dir: spec_dir,
            _a_place: a_place,
            repo_a,
            b_place,
            repo_b,
            gone_root,
        }
    }

    fn bash(&self, cwd: &Path, cmd: &str) -> Output {
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        run_gate(cwd, &self.state.path, payload.as_bytes())
    }

    fn touch_gone(&self) -> String {
        format!("touch {}/x", self.gone_root.display())
    }
}

#[test]
fn foreign_repo_bash_pointing_at_gone_target_old_path_is_allowed() {
    let l = Layout::new();
    let out = l.bash(&l.repo_a, &l.touch_gone());
    assert_allowed(&out, "Bash from repo A at repo B's gone root");
}

#[test]
fn foreign_repo_edit_and_write_are_allowed() {
    let l = Layout::new();
    let file = l.repo_a.join("notes.txt");
    for (tool, input) in [
        (
            "Edit",
            json!({ "file_path": file.to_str().unwrap(), "old_string": "n", "new_string": "m" }),
        ),
        (
            "Write",
            json!({ "file_path": file.to_str().unwrap(), "content": "m\n" }),
        ),
    ] {
        let payload = pretooluse_payload(&l.repo_a, tool, input);
        let out = run_gate(&l.repo_a, &l.state.path, payload.as_bytes());
        assert_allowed(&out, &format!("{tool} in repo A with repo B's gone target"));
    }
}

#[test]
fn control_same_repo_cwd_bash_at_gone_root_is_denied() {
    // cwd = repo B's main checkout: same git common dir as the gone target.
    let l = Layout::new();
    assert!(l.repo_b.exists(), "fixture: repo B is alive");
    let out = l.bash(&l.repo_b, &l.touch_gone());
    assert_denied(&out, "Bash from repo B at its own gone root");
}

#[test]
fn control_undeterminable_caller_repo_bash_at_gone_root_is_denied() {
    // cwd = a plain directory outside any git repo (b_place's parent chain is
    // not a repo; use a fresh temp dir).
    let l = Layout::new();
    let outside = TempPlace::new("fde-fg-outside-");
    let out = l.bash(&outside.path, &l.touch_gone());
    assert_denied(&out, "Bash from a non-repo cwd at a gone root");
    let _ = &l.b_place;
}
