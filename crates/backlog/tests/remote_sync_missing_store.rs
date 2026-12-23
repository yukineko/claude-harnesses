#![cfg(feature = "test-grant-dir")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R9 follow-up I6: `backlog remote sync` with the root-owned trust store
//! missing must fail (nonzero) AND say how to set the store up with sudo, the
//! same guidance `backlog remote list` gives. Today sync only prints
//! "machine-id cannot be read".
//!
//! Written by an independent test author, not the implementer.

mod common;

fn missing_store(f: &common::Fixture) -> String {
    f.home.join("no-such-root-store").to_string_lossy().into_owned()
}

#[test]
fn remote_list_with_missing_store_gives_sudo_setup() {
    // Control: proves the fixture really reaches the missing-store path and
    // that "sudo" guidance is what `list` prints.
    let f = common::Fixture::new("i6-list");
    let dir = missing_store(&f);
    let out = f.run_env(&["remote", "list"], &[("HARNESS_TEST_TRUST_DIR", dir.as_str())]);
    assert_ne!(out.code, 0, "list on a missing store must fail: {}", out.both());
    assert!(out.both().contains("sudo"), "list gives no sudo hint: {}", out.both());
}

#[test]
fn remote_sync_with_missing_store_fails_and_gives_sudo_setup() {
    let f = common::Fixture::new("i6-sync");
    let dir = missing_store(&f);
    let transport = f.home.join("transport");
    std::fs::create_dir_all(&transport).unwrap();
    let t = transport.to_string_lossy().into_owned();
    let out = f.run_env(
        &["remote", "sync", "--transport-dir", t.as_str()],
        &[("HARNESS_TEST_TRUST_DIR", dir.as_str())],
    );
    assert_ne!(out.code, 0, "sync on a missing store must fail: {}", out.both());
    assert!(
        out.both().contains("sudo"),
        "sync on a missing root-owned store must print the sudo setup instructions, got: {}",
        out.both()
    );
}
