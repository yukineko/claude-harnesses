// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec fde-t23 R3 (A3): push.toml is read hard. A symlink (even to a regular
//! file), a FIFO (must not hang) and a file over 64 KiB are undetermined and the
//! delegated push-grant is refused. A broken TOML and non-UTF-8 content still
//! refuse as before.
//!
//! Every refusal is checked by exit code AND by "nothing written", and carries a
//! control: restoring a valid regular push.toml on the SAME fixture must grant.
//!
//! Run: `cargo test -p fde --features test-grant-dir --test t23_r3_push_toml_read`.
#![cfg(feature = "test-grant-dir")]

#[path = "push_delegate_r56_support/mod.rs"]
mod push_delegate_r56_support;
use push_delegate_r56_support::*;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

fn push_toml(fx: &Fx) -> PathBuf {
    fx.home.path().join(".fde/push.toml")
}

fn remove_whatever(p: &PathBuf) {
    if let Ok(m) = fs::symlink_metadata(p) {
        if m.is_dir() {
            fs::remove_dir_all(p).unwrap();
        } else {
            fs::remove_file(p).unwrap();
        }
    }
}

fn assert_refused(fx: &Fx) {
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    let code = o.status.code().unwrap_or(-1);
    assert!(code != 0, "must refuse: {}", text(&o));
    assert!(
        fx.grant_files().is_empty(),
        "refusal must write no grant: {:?}",
        fx.grant_files()
    );
    assert!(
        fx.ow_log("argv.log").is_empty(),
        "refusal must happen BEFORE the review entry is recorded"
    );
}

fn control_valid_regular_grants(fx: &Fx) {
    let p = push_toml(fx);
    remove_whatever(&p);
    fs::write(&p, remotes_toml("")).unwrap();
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

#[test]
fn symlink_push_toml_to_regular_file_is_undetermined_and_refuses() {
    let fx = fixture(None);
    let target = fx.aux.path().join("real-push.toml");
    // The target is a valid, grant-worthy config: only the symlink is wrong.
    fs::write(&target, remotes_toml("")).unwrap();
    fs::create_dir_all(fx.home.path().join(".fde")).unwrap();
    std::os::unix::fs::symlink(&target, push_toml(&fx)).unwrap();
    assert_refused(&fx);
    control_valid_regular_grants(&fx);
}

#[test]
fn fifo_push_toml_does_not_hang_and_refuses() {
    let fx = fixture(None);
    fs::create_dir_all(fx.home.path().join(".fde")).unwrap();
    let st = Command::new("mkfifo").arg(push_toml(&fx)).status().unwrap();
    assert!(st.success(), "mkfifo must be available to run this test");
    // Run in a thread so a hang becomes a test failure instead of a stuck run.
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        assert_refused(&fx);
        control_valid_regular_grants(&fx);
        let _ = tx.send(());
    });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(()) => {}
        Err(mpsc::RecvTimeoutError::Timeout) => {
            panic!("push-grant hung on a FIFO push.toml (no result within 30s)")
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            panic!("FIFO push.toml: refusal or control assertion failed in worker")
        }
    }
}

#[test]
fn oversized_push_toml_is_undetermined_and_refuses() {
    let fx = fixture(None);
    fs::create_dir_all(fx.home.path().join(".fde")).unwrap();
    // Valid grant-worthy TOML padded by a comment to just over 64 KiB.
    let mut body = remotes_toml("");
    body.push_str("# ");
    body.push_str(&"x".repeat(64 * 1024 + 16));
    body.push('\n');
    assert!(body.len() > 64 * 1024);
    fs::write(push_toml(&fx), body).unwrap();
    assert_refused(&fx);
    control_valid_regular_grants(&fx);
}

#[test]
fn broken_toml_push_toml_still_refuses() {
    let fx = fixture(Some("remotes = = [[ not toml\n"));
    assert_refused(&fx);
    control_valid_regular_grants(&fx);
}

#[test]
fn non_utf8_push_toml_still_refuses() {
    let fx = fixture(None);
    fs::create_dir_all(fx.home.path().join(".fde")).unwrap();
    let mut b = remotes_toml("").into_bytes();
    b.extend_from_slice(b"# \xff\xfe\xfd\n");
    fs::write(push_toml(&fx), b).unwrap();
    assert_refused(&fx);
    control_valid_regular_grants(&fx);
}
