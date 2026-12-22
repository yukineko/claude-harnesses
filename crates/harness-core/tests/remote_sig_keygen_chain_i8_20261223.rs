#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R9 finding I8 (docs/specs/remote-coordination.md §14.7): `ssh_keygen_check`
//! lstat-checks only the candidate file, not the directory chain above it. A
//! user-writable ancestor lets a non-root process rename or replace the binary
//! between the check and the exec, so the file's own owner/mode proves nothing.
//!
//! Written by the test author, not the implementer (CLAUDE.md 2(a)), RED first.
//!
//! Anchor decision: the keygen chain check uses the SAME anchor as
//! `trust_store_check` — `HARNESS_TEST_TRUST_ANCHOR` under the feature, `/`
//! in production (the anchor itself is exempt; every component below it down
//! to the candidate's parent is checked). The existing seams already express
//! this (anchor, owner uid, candidate path), so NO new seam is needed.
//!
//! Chain rule pinned here, per component strictly between the anchor and the
//! candidate: lstat (a symlink is refused), is a directory, owner is root (or
//! the seam uid), and not group/world-writable. A sticky bit does NOT excuse
//! a writable directory: `/tmp`-style 1777 is refused, because the sticky bit
//! only stops deleting other users' entries, not creating a new entry or
//! renaming the owner's own.
//!
//! Every refusal must name the exact `sudo` fix, as for the other §14 checks.

use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use harness_core::remote_sig::ssh_keygen_check;

static ENV: Mutex<()> = Mutex::new(());

fn lock() -> std::sync::MutexGuard<'static, ()> {
    let g = ENV.lock().unwrap_or_else(|p| p.into_inner());
    for k in [
        "HARNESS_TEST_TRUST_DIR",
        "HARNESS_TEST_TRUST_OWNER_UID",
        "HARNESS_TEST_TRUST_ANCHOR",
        "HARNESS_TEST_SSH_KEYGEN",
    ] {
        std::env::remove_var(k);
    }
    g
}

fn mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

struct Tree {
    _tmp: tempfile::TempDir,
    anchor: PathBuf,
}

/// An anchor directory with the seams pointing at it; "root" is the current uid.
fn tree() -> Tree {
    let tmp = tempfile::tempdir().unwrap();
    let anchor = tmp.path().canonicalize().unwrap();
    let uid = std::fs::metadata(&anchor).unwrap().uid();
    std::env::set_var("HARNESS_TEST_TRUST_OWNER_UID", uid.to_string());
    std::env::set_var("HARNESS_TEST_TRUST_ANCHOR", &anchor);
    Tree { _tmp: tmp, anchor }
}

/// Create `dir` (all components 0755) and a 0755 file `ssh-keygen` in it.
fn keygen_in(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let mut d = dir.to_path_buf();
    while d.starts_with(std::env::var("HARNESS_TEST_TRUST_ANCHOR").unwrap()) {
        if d == Path::new(&std::env::var("HARNESS_TEST_TRUST_ANCHOR").unwrap()) {
            break;
        }
        mode(&d, 0o755);
        d = d.parent().unwrap().to_path_buf();
    }
    let p = dir.join("ssh-keygen");
    std::fs::write(&p, b"#!/bin/sh\nexit 0\n").unwrap();
    mode(&p, 0o755);
    p
}

fn assert_refused_with_sudo(r: anyhow::Result<()>, what: &str) {
    let e = r.expect_err(&format!("{what}: must be refused"));
    let msg = format!("{e:#}");
    assert!(
        msg.contains("sudo"),
        "{what}: the refusal must name the sudo fix, got: {msg}"
    );
}

#[test]
fn control_whole_chain_owned_and_0755_is_accepted() {
    let _e = lock();
    let t = tree();
    let p = keygen_in(&t.anchor.join("usr").join("bin"));
    ssh_keygen_check(&p).expect("a fully root-owned 0755 chain must be accepted");
}

#[test]
fn writable_parent_dir_is_refused() {
    let _e = lock();
    let t = tree();
    let dir = t.anchor.join("usr").join("bin");
    let p = keygen_in(&dir);
    for m in [0o775, 0o757, 0o777] {
        mode(&dir, m);
        assert_refused_with_sudo(ssh_keygen_check(&p), &format!("parent dir mode {m:o}"));
    }
}

#[test]
fn sticky_world_writable_parent_dir_is_refused() {
    let _e = lock();
    let t = tree();
    let dir = t.anchor.join("usr").join("bin");
    let p = keygen_in(&dir);
    mode(&dir, 0o1777);
    assert_refused_with_sudo(ssh_keygen_check(&p), "1777 parent dir");
}

#[test]
fn writable_ancestor_dir_between_anchor_and_parent_is_refused() {
    let _e = lock();
    let t = tree();
    let p = keygen_in(&t.anchor.join("usr").join("local").join("bin"));
    let ancestors = [t.anchor.join("usr"), t.anchor.join("usr").join("local")];
    for a in &ancestors {
        for m in [0o775, 0o777, 0o1777] {
            mode(a, m);
            assert_refused_with_sudo(
                ssh_keygen_check(&p),
                &format!("ancestor {} mode {m:o}", a.display()),
            );
        }
        mode(a, 0o755);
    }
}

#[test]
fn symlink_ancestor_is_refused() {
    let _e = lock();
    let t = tree();
    let real = keygen_in(&t.anchor.join("real").join("bin"));
    assert!(real.exists());
    let link = t.anchor.join("link");
    symlink(t.anchor.join("real"), &link).unwrap();
    let via = link.join("bin").join("ssh-keygen");
    assert_refused_with_sudo(ssh_keygen_check(&via), "symlinked ancestor directory");
}

#[test]
fn symlink_parent_dir_is_refused() {
    let _e = lock();
    let t = tree();
    let real = keygen_in(&t.anchor.join("realbin"));
    assert!(real.exists());
    let link = t.anchor.join("usr");
    std::fs::create_dir_all(&link).unwrap();
    mode(&link, 0o755);
    let linkbin = link.join("bin");
    symlink(t.anchor.join("realbin"), &linkbin).unwrap();
    assert_refused_with_sudo(
        ssh_keygen_check(&linkbin.join("ssh-keygen")),
        "symlinked parent directory",
    );
}
