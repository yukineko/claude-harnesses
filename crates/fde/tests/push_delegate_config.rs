// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec fde-delegate-all R6 (A4): the human-only override is
//! `<pw_dir>/.fde/push.toml` key `push = "human" | "delegated"`. `human` makes
//! `fde push-grant --delegated` exit 1; an absent file or absent key means
//! delegated; an unreadable file or an unknown value means human (restrictive).
//!
//! Every refusal test carries a control: after the refusal the SAME fixture is
//! flipped to `push = "delegated"` and must grant, so the refusal is proven to be
//! caused by the config and not by some other precondition.
//!
//! Run: `cargo test -p fde --features test-grant-dir --test push_delegate_config`.
#![cfg(feature = "test-grant-dir")]

mod push_delegate_r56_support;
use push_delegate_r56_support::*;
use std::fs;

fn push_toml(fx: &Fx) -> std::path::PathBuf {
    fx.home.path().join(".fde/push.toml")
}

/// Flip the account config to delegated and assert a grant is written.
fn control_delegated_grants(fx: &Fx) {
    let p = push_toml(fx);
    if p.is_dir() {
        fs::remove_dir_all(&p).unwrap();
    }
    fs::create_dir_all(fx.home.path().join(".fde")).unwrap();
    fs::write(&p, remotes_toml("push = \"delegated\"\n")).unwrap();
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "control: {}", text(&o));
    assert_eq!(
        fx.grant_files().len(),
        1,
        "control must grant: {}",
        text(&o)
    );
}

fn assert_human_refusal(fx: &Fx, codes: &[i32]) {
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    let code = o.status.code().unwrap_or(-1);
    assert!(
        codes.contains(&code),
        "expected one of {codes:?}: {}",
        text(&o)
    );
    assert!(
        fx.grant_files().is_empty(),
        "human config must write no grant: {:?}",
        fx.grant_files()
    );
    assert!(
        fx.ow_log("argv.log").is_empty(),
        "human config must refuse BEFORE the review entry is recorded"
    );
}

#[test]
fn push_human_exits_1_with_no_grant() {
    let fx = fixture(Some(&remotes_toml("push = \"human\"\n")));
    assert_human_refusal(&fx, &[1]);
    control_delegated_grants(&fx);
}

#[test]
fn push_delegated_proceeds() {
    let fx = fixture(Some(&remotes_toml("push = \"delegated\"\n")));
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(fx.grant_files().len(), 1);
}

#[test]
fn absent_key_means_delegated() {
    let fx = fixture(Some(&remotes_toml("")));
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(fx.grant_files().len(), 1);
}

/// R6 says an absent file means delegated (not human). R2 independently refuses
/// when push.toml lists no remotes, so with no file the refusal reason must be the
/// R2 `remotes` reason and never the human override. The control proves the same
/// fixture grants once `remotes` exists.
#[test]
fn absent_file_is_not_treated_as_human() {
    let fx = fixture(None);
    assert!(!push_toml(&fx).exists());
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(1), "{}", text(&o));
    let err = String::from_utf8_lossy(&o.stderr).to_string();
    assert!(
        err.contains("remotes"),
        "refusal must name `remotes`, not the human override: {err}"
    );
    assert!(
        !err.contains("human"),
        "absent file must not be reported as human: {err}"
    );
    assert!(fx.grant_files().is_empty());
    control_delegated_grants(&fx);
}

#[test]
fn unknown_value_means_human() {
    let fx = fixture(Some(&remotes_toml("push = \"maybe\"\n")));
    assert_human_refusal(&fx, &[1]);
    control_delegated_grants(&fx);
}

#[test]
fn unreadable_file_a_directory_means_human() {
    let fx = fixture(None);
    fs::create_dir_all(push_toml(&fx)).unwrap();
    // exit 1 (human) or 2 (undetermined) are both restrictive; never a grant.
    assert_human_refusal(&fx, &[1, 2]);
    control_delegated_grants(&fx);
}
