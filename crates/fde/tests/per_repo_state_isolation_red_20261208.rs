// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Per-repo isolation of fde state (user request 2026-12-08: fde is per
//! project, so it must be managed per repo).
//!
//! Contract under test: a gone registered target of repo B must not affect the
//! gate decision for a session whose cwd is in an unrelated repo A. Today the
//! state dir is machine-global, so repo A's unresolvable Bash word is denied
//! because of repo B's gone target (RED).
//!
//! Written by an independent test author; the implementer must not edit it
//! to pass.

mod common;

use std::fs;
use std::path::PathBuf;
use std::process::Output;

use serde_json::{json, Value};

use common::{
    code, init_repo_at, pretooluse_payload, run_fde, run_gate, show, write_spec, TempPlace,
};

struct Layout {
    /// Parent of repo B (outside it); exists after B is deleted.
    b_parent: TempPlace,
    repo_a: PathBuf,
    _a_place: TempPlace,
    state: TempPlace,
    _spec_dir: TempPlace,
}

impl Layout {
    /// Registers a target in repo B, then deletes repo B (gone).
    fn new() -> Self {
        let b_parent = TempPlace::new("fde-pr-b-");
        let repo_b = init_repo_at(&b_parent.path.join("repob"));
        let a_place = TempPlace::new("fde-pr-a-");
        let repo_a = init_repo_at(&a_place.path.join("repoa"));
        fs::write(repo_a.join("notes.txt"), "n\n").expect("write notes.txt");
        let state = TempPlace::new("fde-pr-state-");
        let spec_dir = TempPlace::new("fde-pr-spec-");
        let spec = write_spec(&spec_dir.path, "spec.toml", "pr", &[("R1", "one")]);
        let out = run_fde(
            &repo_b,
            &state.path,
            &["begin", "--spec", spec.to_str().unwrap()],
        );
        assert_eq!(code(&out), Some(0), "fixture: begin: {}", show(&out));
        fs::remove_dir_all(&repo_b).expect("delete repo B");
        let st = run_fde(
            &b_parent.path,
            &state.path,
            &["status", repo_b.to_str().unwrap()],
        );
        assert!(
            String::from_utf8_lossy(&st.stderr).contains("gone"),
            "fixture: target must be gone: {}",
            show(&st)
        );
        Layout {
            b_parent,
            repo_a,
            _a_place: a_place,
            state,
            _spec_dir: spec_dir,
        }
    }

    fn gate(&self, cwd: &std::path::Path, cmd: &str) -> Output {
        let payload = pretooluse_payload(cwd, "Bash", json!({ "command": cmd }));
        run_gate(cwd, &self.state.path, payload.as_bytes())
    }
}

fn decision(out: &Output) -> Option<String> {
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.pointer("/hookSpecificOutput/permissionDecision")
        .and_then(|d| d.as_str())
        .map(str::to_owned)
}

/// `cat notes.txt/x` fails canonicalization with ENOTDIR (notes.txt is a
/// regular file): the same "cannot be resolved" shape as the observed incident
/// (ENAMETOOLONG), deterministic on any filesystem.
const UNRESOLVABLE: &str = "cat notes.txt/x";

#[test]
#[ignore = "RED(00645676): fde state is machine-global; a gone target of another repo blocks this repo's gate"]
fn other_repos_gone_target_does_not_block_this_repos_gate() {
    let l = Layout::new();
    let out = l.gate(&l.repo_a, UNRESOLVABLE);
    assert_ne!(
        decision(&out).as_deref(),
        Some("deny"),
        "repo A's gate must not be affected by repo B's gone target: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(0), "allow exits 0: {}", show(&out));
}

#[test]
fn control_gone_target_still_denies_outside_cwd_of_its_own_repo() {
    // Control: the gone-target machinery is live and this payload shape is
    // deniable. cwd = parent of the deleted repo B (B itself cannot be a cwd).
    let l = Layout::new();
    fs::write(l.b_parent.path.join("notes.txt"), "n\n").expect("write notes.txt");
    let out = l.gate(&l.b_parent.path, UNRESOLVABLE);
    assert_eq!(
        decision(&out).as_deref(),
        Some("deny"),
        "gone target must still deny: {}",
        show(&out)
    );
    assert_eq!(code(&out), Some(2), "deny exits 2: {}", show(&out));
}
