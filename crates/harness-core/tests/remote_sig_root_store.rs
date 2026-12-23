#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md §14 (user ruling 2026-12-23, 「OS 権限を足す (推奨)」):
//! the trust store is root-owned and not user-writable, and the verifier
//! checks owner and mode before it looks at any signature.
//!
//! Written by the test author, not the implementer (CLAUDE.md 2(a)), RED
//! first. The names pinned here (spec §14.6):
//!
//! - `harness_core::remote_sig::trust_store_check(dir) -> Result<()>`
//! - `harness_core::remote_sig::ssh_keygen_check(path) -> Result<()>`
//! - `harness_core::remote_sig::ssh_keygen_path()` applies the check
//! - `verify_answer` runs `trust_store_check(remote)` FIRST
//! - env seam (feature `test-grant-dir` only): `HARNESS_TEST_TRUST_OWNER_UID`
//!   (the uid treated as root), `HARNESS_TEST_TRUST_ANCHOR` (the directory
//!   standing for `/`: checked from its children down, itself exempt),
//!   `HARNESS_TEST_SSH_KEYGEN` (single candidate; owner expectation becomes
//!   the seam uid only when this is set).
//!
//! Every refusal must tell the human the exact `sudo` fix, so each refusal
//! test also requires the word "sudo" in the message.

use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use harness_core::remote_sig::{
    ssh_keygen_check, ssh_keygen_path, trust_store_check, verify_answer, MachineCheck,
};

/// The env seam is process-global; tests run one at a time.
static ENV: Mutex<()> = Mutex::new(());

struct Env {
    _g: std::sync::MutexGuard<'static, ()>,
}

fn lock() -> Env {
    let g = ENV.lock().unwrap_or_else(|p| p.into_inner());
    for k in [
        "HARNESS_TEST_TRUST_DIR",
        "HARNESS_TEST_TRUST_OWNER_UID",
        "HARNESS_TEST_TRUST_ANCHOR",
        "HARNESS_TEST_SSH_KEYGEN",
    ] {
        std::env::remove_var(k);
    }
    Env { _g: g }
}

fn mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

struct Store {
    _tmp: tempfile::TempDir,
    anchor: PathBuf,
    dir: PathBuf,
    uid: u32,
}

/// anchor/etc/harness/remote with `trusted-keys` and `machine-id`, all
/// owned by the current uid (which the seam declares to be "root"), dirs
/// 0755, files 0644.
fn good_store() -> Store {
    let tmp = tempfile::tempdir().unwrap();
    let anchor = tmp.path().canonicalize().unwrap();
    let uid = std::fs::metadata(&anchor).unwrap().uid();
    let dir = anchor.join("etc").join("harness").join("remote");
    std::fs::create_dir_all(&dir).unwrap();
    for d in [
        anchor.join("etc"),
        anchor.join("etc").join("harness"),
        dir.clone(),
    ] {
        mode(&d, 0o755);
    }
    for f in ["trusted-keys", "machine-id"] {
        std::fs::write(dir.join(f), "x\n").unwrap();
        mode(&dir.join(f), 0o644);
    }
    Store {
        _tmp: tmp,
        anchor,
        dir,
        uid,
    }
}

fn seam(s: &Store, owner: u32) {
    std::env::set_var("HARNESS_TEST_TRUST_OWNER_UID", owner.to_string());
    std::env::set_var("HARNESS_TEST_TRUST_ANCHOR", &s.anchor);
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
fn correct_owner_modes_and_dirs_are_accepted() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    trust_store_check(&s.dir).expect("a root-owned 0644/0755 store must be accepted");
}

#[test]
fn owner_mismatch_is_refused() {
    let _e = lock();
    let s = good_store();
    // Expected owner is "root" (here uid+1), actual owner is the current uid.
    seam(&s, s.uid + 1);
    assert_refused_with_sudo(trust_store_check(&s.dir), "owner mismatch");
}

#[test]
fn group_writable_file_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    mode(&s.dir.join("trusted-keys"), 0o664);
    assert_refused_with_sudo(trust_store_check(&s.dir), "mode 0664 trusted-keys");
}

#[test]
fn world_writable_file_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    mode(&s.dir.join("trusted-keys"), 0o666);
    assert_refused_with_sudo(trust_store_check(&s.dir), "mode 0666 trusted-keys");
}

#[test]
fn group_writable_machine_id_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    mode(&s.dir.join("machine-id"), 0o664);
    assert_refused_with_sudo(trust_store_check(&s.dir), "mode 0664 machine-id");
}

#[test]
fn present_revoked_keys_is_checked_too() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let r = s.dir.join("revoked-keys");
    std::fs::write(&r, "").unwrap();
    mode(&r, 0o666);
    assert_refused_with_sudo(trust_store_check(&s.dir), "mode 0666 revoked-keys");
}

#[test]
fn absent_revoked_keys_means_nothing_revoked_and_is_accepted() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    assert!(!s.dir.join("revoked-keys").exists());
    trust_store_check(&s.dir).expect("an absent revoked-keys is not a refusal (R3)");
}

#[test]
fn group_writable_store_dir_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    mode(&s.dir, 0o775);
    assert_refused_with_sudo(trust_store_check(&s.dir), "group-writable store dir");
}

#[test]
fn group_writable_ancestor_dir_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    mode(&s.anchor.join("etc"), 0o775);
    assert_refused_with_sudo(trust_store_check(&s.dir), "group-writable ancestor");
}

#[test]
fn symlinked_file_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let real = s.anchor.join("elsewhere-keys");
    std::fs::write(&real, "x\n").unwrap();
    mode(&real, 0o644);
    let f = s.dir.join("trusted-keys");
    std::fs::remove_file(&f).unwrap();
    symlink(&real, &f).unwrap();
    assert_refused_with_sudo(trust_store_check(&s.dir), "symlinked trusted-keys");
}

#[test]
fn symlinked_ancestor_dir_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    // anchor/via -> anchor/etc ; the store is addressed through the link.
    let via = s.anchor.join("via");
    symlink(s.anchor.join("etc"), &via).unwrap();
    let through = via.join("harness").join("remote");
    assert_refused_with_sudo(trust_store_check(&through), "symlinked ancestor dir");
}

#[test]
fn symlinked_store_dir_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let link = s.anchor.join("remote-link");
    symlink(&s.dir, &link).unwrap();
    assert_refused_with_sudo(trust_store_check(&link), "symlinked store dir");
}

#[test]
fn missing_trusted_keys_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    std::fs::remove_file(s.dir.join("trusted-keys")).unwrap();
    assert_refused_with_sudo(trust_store_check(&s.dir), "missing trusted-keys");
}

#[test]
fn directory_in_place_of_a_file_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let f = s.dir.join("trusted-keys");
    std::fs::remove_file(&f).unwrap();
    std::fs::create_dir(&f).unwrap();
    mode(&f, 0o755);
    assert_refused_with_sudo(trust_store_check(&s.dir), "trusted-keys is a directory");
}

#[test]
fn stat_error_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    // A directory with no search permission makes lstat of its children fail
    // (EACCES). Skipped only when that cannot fail (running as uid 0).
    mode(&s.dir, 0o000);
    let probe = std::fs::symlink_metadata(s.dir.join("trusted-keys"));
    let r = trust_store_check(&s.dir);
    mode(&s.dir, 0o755);
    if probe.is_ok() {
        eprintln!("running with privileges that bypass mode 000; stat error not reproducible");
        return;
    }
    assert_refused_with_sudo(r, "stat error");
}

#[test]
fn anchor_that_is_not_an_ancestor_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let other = tempfile::tempdir().unwrap();
    std::env::set_var("HARNESS_TEST_TRUST_ANCHOR", other.path());
    assert_refused_with_sudo(trust_store_check(&s.dir), "anchor not an ancestor");
}

#[test]
fn verify_answer_checks_the_store_before_anything_else() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    mode(&s.dir.join("trusted-keys"), 0o666);
    // The answer file does not exist: the only way to get a message naming
    // sudo is to have inspected the store first.
    let r = verify_answer(
        &s.anchor.join("no-such-answer.json"),
        &s.dir,
        MachineCheck::Required,
    );
    let Err(e) = r else {
        panic!("a writable trust store must be refused")
    };
    let msg = format!("{e:#}");
    assert!(msg.contains("sudo"), "got: {msg}");
}

#[test]
fn verify_answer_does_not_blame_a_good_store() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let r = verify_answer(
        &s.anchor.join("no-such-answer.json"),
        &s.dir,
        MachineCheck::Required,
    );
    let Err(e) = r else {
        panic!("a missing answer file is a refusal")
    };
    let msg = format!("{e:#}");
    assert!(
        !msg.contains("sudo"),
        "a good store must not produce a sudo hint: {msg}"
    );
}

// ------------------------------------------------------------- ssh-keygen

fn fake_keygen(s: &Store, m: u32) -> PathBuf {
    let p = s.anchor.join("ssh-keygen");
    std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
    mode(&p, m);
    p
}

#[test]
fn ssh_keygen_owned_by_root_and_not_group_writable_is_accepted() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let p = fake_keygen(&s, 0o755);
    ssh_keygen_check(&p).expect("root-owned 0755 ssh-keygen must be accepted");
}

#[test]
fn ssh_keygen_not_owned_by_root_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid + 1);
    // Without HARNESS_TEST_SSH_KEYGEN the expectation is a hard uid 0, which a
    // test-owned file can never satisfy either way.
    let p = fake_keygen(&s, 0o755);
    assert_refused_with_sudo(ssh_keygen_check(&p), "ssh-keygen owner");
}

#[test]
fn ssh_keygen_group_or_world_writable_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    for m in [0o775, 0o757, 0o777] {
        let p = fake_keygen(&s, m);
        assert_refused_with_sudo(ssh_keygen_check(&p), &format!("ssh-keygen mode {m:o}"));
    }
}

#[test]
fn ssh_keygen_symlink_is_refused() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let real = fake_keygen(&s, 0o755);
    let link = s.anchor.join("ssh-keygen-link");
    symlink(&real, &link).unwrap();
    assert_refused_with_sudo(ssh_keygen_check(&link), "ssh-keygen symlink");
}

#[test]
fn ssh_keygen_path_applies_the_check_to_the_chosen_candidate() {
    let _e = lock();
    let s = good_store();
    seam(&s, s.uid);
    let p = fake_keygen(&s, 0o775);
    std::env::set_var("HARNESS_TEST_SSH_KEYGEN", &p);
    assert!(
        ssh_keygen_path().is_err(),
        "a group-writable ssh-keygen must not be returned"
    );
    mode(&p, 0o755);
    assert_eq!(ssh_keygen_path().unwrap(), p);
}
