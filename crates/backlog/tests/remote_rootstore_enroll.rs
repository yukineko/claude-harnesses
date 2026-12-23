#![cfg(feature = "test-grant-dir")]
// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/remote-coordination.md §14.4 (user ruling 2026-12-23): the trust
//! store is root-owned, so `backlog remote enroll|revoke` must be run as root
//! (`sudo backlog remote enroll ...`) and refuse otherwise, writing nothing.
//!
//! Written by the test author, not the implementer (CLAUDE.md 2(a)), RED
//! first. Seam (spec §14.6): `HARNESS_TEST_TRUST_OWNER_UID` is the uid that
//! counts as root; the fixture sets it to the current uid
//! (tests/common/mod.rs), so the "not root" case overrides it to uid+1.

mod common;

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::Fixture;

fn keygen(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let key = dir.join("k");
    let st = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-C", "k", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(st.success());
    key
}

fn fingerprint(key: &Path) -> String {
    let o = Command::new("ssh-keygen")
        .args(["-lf"])
        .arg(format!("{}.pub", key.display()))
        .output()
        .unwrap();
    String::from_utf8_lossy(&o.stdout)
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned()
}

fn enroll_args(key: &Path, fpr: &str) -> Vec<String> {
    [
        "remote",
        "enroll",
        "--kind",
        "answer",
        "--key-file",
        &format!("{}.pub", key.display()),
        "--fingerprint",
        fpr,
        "--storage",
        "presence-required",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect()
}

#[test]
fn enroll_refuses_when_not_root_names_sudo_and_writes_nothing() {
    let f = Fixture::new("rootstore-enroll");
    let key = keygen(&f.home.join("keys"));
    let fpr = fingerprint(&key);
    let uid = std::fs::metadata(&f.home).unwrap().uid();
    let not_me = (uid + 1).to_string();
    let args = enroll_args(&key, &fpr);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    let o = f.run_env(&argv, &[("HARNESS_TEST_TRUST_OWNER_UID", &not_me)]);
    assert_ne!(o.code, 0, "must be refused when not root: {}", o.both());
    assert!(
        o.both().contains("sudo"),
        "the refusal must tell the human to use sudo: {}",
        o.both()
    );
    let store = f.home.join(".harness").join("remote");
    assert!(
        !store.join("trusted-keys").exists(),
        "a refused enroll must write nothing"
    );
}

#[test]
fn revoke_refuses_when_not_root_and_names_sudo() {
    let f = Fixture::new("rootstore-revoke");
    let key = keygen(&f.home.join("keys"));
    let fpr = fingerprint(&key);
    let uid = std::fs::metadata(&f.home).unwrap().uid();
    let not_me = (uid + 1).to_string();
    let o = f.run_env(
        &["remote", "revoke", "--fingerprint", &fpr],
        &[("HARNESS_TEST_TRUST_OWNER_UID", &not_me)],
    );
    assert_ne!(o.code, 0, "must be refused when not root: {}", o.both());
    assert!(o.both().contains("sudo"), "got: {}", o.both());
    let store = f.home.join(".harness").join("remote");
    assert!(
        !store.join("revoked-keys").exists(),
        "a refused revoke must write nothing"
    );
}

#[test]
fn enroll_as_root_writes_a_0644_file_in_a_0755_dir() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new("rootstore-enroll-ok");
    let key = keygen(&f.home.join("keys"));
    let fpr = fingerprint(&key);
    let args = enroll_args(&key, &fpr);
    let argv: Vec<&str> = args.iter().map(String::as_str).collect();
    // Fixture default: the current uid is "root" for the seam.
    let o = f.run(&argv);
    assert_eq!(o.code, 0, "enroll as root must succeed: {}", o.both());
    let store = f.home.join(".harness").join("remote");
    let m = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(m(&store.join("trusted-keys")), 0o644);
    assert_eq!(m(&store), 0o755);
}
