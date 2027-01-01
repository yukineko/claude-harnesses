// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog c2d4f70b: `scripts/remove-merged-worktree.py` (post-merge) must keep
//! a just-merged worktree that is a registered fde target; removing it leaves
//! the target "gone" before `fde forget` ran.
//!
//! Black box: the target is registered with the real `fde begin`; the script
//! gets the same `FDE_STATE_DIR` and the built `fde` first on `PATH`.
//!
//! Written by a test author independent of the implementer (CLAUDE.md 2(a)).

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use common::{code, fde_bin, git, init_repo_at, run_fde, show, TempPlace};

struct Fx {
    _parent: TempPlace,
    main: PathBuf,
    wt: PathBuf,
    state: TempPlace,
    _spec_dir: TempPlace,
    home: TempPlace,
}

impl Fx {
    /// A primary tree plus a linked worktree on branch `feat` with one commit;
    /// `register` makes that worktree an fde target.
    fn new(register: bool) -> Self {
        let parent = TempPlace::new("fde-pmt-parent-");
        let main = init_repo_at(&parent.path.join("proj"));
        git(&main, &["branch", "-M", "main"]);
        let wt = main.parent().unwrap().join("wt-feat");
        git(
            &main,
            &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
        );
        std::fs::write(wt.join("feat.txt"), "feat\n").unwrap();
        git(&wt, &["add", "feat.txt"]);
        git(&wt, &["commit", "-q", "-m", "feat"]);
        let state = TempPlace::new("fde-pmt-state-");
        let spec_dir = TempPlace::new("fde-pmt-spec-");
        if register {
            let spec = common::write_spec(&spec_dir.path, "spec.toml", "pmt", &[("R1", "one")]);
            let out = run_fde(
                &wt,
                &state.path,
                &["begin", "--spec", spec.to_str().unwrap()],
            );
            assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        }
        assert_eq!(
            git(&wt, &["status", "--porcelain", "--ignored"]),
            "",
            "fixture: the worktree must be clean"
        );
        Fx {
            _parent: parent,
            main,
            wt,
            state,
            _spec_dir: spec_dir,
            home: TempPlace::new("fde-pmt-home-"),
        }
    }

    /// Merge `feat` into main, then run the cleanup script; returns its output.
    fn merge_and_clean(&self) -> String {
        git(
            &self.main,
            &["merge", "--no-ff", "-q", "-m", "merge feat", "feat"],
        );
        let script =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/remove-merged-worktree.py");
        let path = format!(
            "{}:{}",
            Path::new(fde_bin()).parent().unwrap().display(),
            std::env::var("PATH").unwrap()
        );
        let out = Command::new("python3")
            .arg(&script)
            .current_dir(&self.main)
            .env("PATH", path)
            .env("HOME", &self.home.path)
            .env("FDE_STATE_DIR", &self.state.path)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("run remove-merged-worktree.py");
        assert!(out.status.success(), "script: {}", show(&out));
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

/// Control: an unregistered merged worktree is removed.
#[test]
fn guard_unregistered_merged_worktree_is_removed() {
    let f = Fx::new(false);
    let log = f.merge_and_clean();
    assert!(!f.wt.exists(), "must be removed: {log}");
}

#[test]
#[ignore = "backlog RED: c2d4f70b post-merge removes a worktree that is a registered fde target"]
fn registered_fde_target_worktree_is_kept() {
    let f = Fx::new(true);
    let log = f.merge_and_clean();
    assert!(
        f.wt.exists(),
        "a registered fde target must not be removed: {log}"
    );
}
