#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro: with `core.fileMode=false`, the `tree_identity.tree` that tdd
//! records for a CLEAN work tree differs from `HEAD^{tree}`, because
//! `content_tree` builds its tree in an empty throwaway index and a file that
//! is 100755 in HEAD is re-recorded as 100644 there (no stat/mode info to
//! inherit, and fileMode=false makes git ignore the on-disk exec bit).
//!
//! Observed 2026-11-30 in the harness repo (core.fileMode=false): HEAD tree
//! 545937a8..., tdd-recorded tree 9e61589e...; the diff was mode-only
//! (`:100755 100644 ... M .githooks/pre-commit`). condukt's merge proof
//! contract then refuses every fix/feature task ("GREEN was taken on tree X,
//! the branch tip's tree without the proof dir is Y").
//!
//! The RED proof is taken on the clean committed tree, so its
//! `tree_identity.tree` must equal `git rev-parse HEAD^{tree}`.

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tdd(home: &Path, cwd: &Path, args: &[&str]) -> Output {
    harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_tdd")))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .stdin(Stdio::null())
        .output()
        .expect("tdd runs")
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let o = harness_core::git_env::scrub(&mut Command::new("git"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("git runs");
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

/// Commit one 100755 file and one 100644 file under the given fileMode, leave
/// the work tree clean, take a RED proof, return (HEAD^{tree}, recorded tree).
fn head_tree_and_recorded(tag: &str, file_mode: &str, exec: bool) -> (String, String) {
    let d = Dir(std::env::temp_dir().join(format!("tdd-fm-{tag}-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&d.0);
    let home = d.0.join("home");
    let work = d.0.join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&work).unwrap();
    git(&work, &["init", "-q", "-b", "main"]);
    git(&work, &["config", "user.email", "t@example.invalid"]);
    git(&work, &["config", "user.name", "t"]);
    git(&work, &["config", "core.fileMode", file_mode]);
    std::fs::write(work.join(".gitignore"), "target/\n").unwrap();
    std::fs::write(work.join("plain.txt"), "plain\n").unwrap();
    std::fs::write(work.join("run.sh"), "#!/bin/sh\necho hi\n").unwrap();
    git(&work, &["add", ".gitignore", "plain.txt", "run.sh"]);
    if exec {
        git(&work, &["update-index", "--chmod=+x", "run.sh"]);
        // Keep the on-disk mode consistent with the index so fileMode=true
        // sees a clean tree (fileMode=false ignores it either way).
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(work.join("run.sh"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    }
    git(&work, &["commit", "-q", "--no-verify", "-m", "init"]);

    let ls = git(&work, &["ls-tree", "HEAD", "run.sh"]);
    let want = if exec { "100755" } else { "100644" };
    assert!(
        ls.starts_with(want),
        "setup: run.sh must be {want} in HEAD, got: {ls}"
    );
    assert_eq!(git(&work, &["status", "--porcelain"]), "", "setup: clean");

    let red = tdd(&home, &work, &["red", "--task", "t1", "--cmd", "false"]);
    assert_eq!(red.status.code(), Some(0), "RED recorded: {red:?}");
    let p = work.join(".tdd").join("t1.red.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
    let recorded = v["tree_identity"]["tree"]
        .as_str()
        .unwrap_or_else(|| panic!("tree undetermined: {}", v["tree_identity"]))
        .to_string();
    (git(&work, &["rev-parse", "HEAD^{tree}"]), recorded)
}

#[test]
fn control_tree_matches_head_when_filemode_true_with_exec_bit() {
    let (head, rec) = head_tree_and_recorded("ctl-true", "true", true);
    assert_eq!(rec, head, "control: fileMode=true");
}

#[test]
fn control_tree_matches_head_when_filemode_false_without_exec_bit() {
    let (head, rec) = head_tree_and_recorded("ctl-noexec", "false", false);
    assert_eq!(rec, head, "control: fileMode=false, no 100755 file");
}

#[test]
fn tree_identity_matches_head_tree_when_filemode_false_with_exec_bit() {
    let (head, rec) = head_tree_and_recorded("red", "false", true);
    assert_eq!(
        rec, head,
        "clean work tree: tdd-recorded tree_identity.tree must equal HEAD^{{tree}} \
         even when core.fileMode=false and a file is 100755 in HEAD"
    );
}
