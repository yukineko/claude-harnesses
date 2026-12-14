// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec fde-t23 R2 (A1, A3): the human-only override `push = "human"` is also
//! read from `<home>/.fde/push-human.toml`. When it says `human`, the delegated
//! push-grant is refused whatever push.toml says. A missing push-human.toml means
//! no override. An unreadable / broken / non-regular / symlink / over-64-KiB
//! push-human.toml is undetermined and refuses. push.toml `push = "human"` still
//! refuses (existing behaviour).
//!
//! Every refusal is checked by exit code AND by "nothing written" (no grant file,
//! no review entry recorded), and carries a control: removing the offending
//! push-human.toml from the SAME fixture must grant.
//!
//! Run: `cargo test -p fde --features test-grant-dir --test t23_r2_push_human`.
#![cfg(feature = "test-grant-dir")]

#[path = "push_delegate_r56_support/mod.rs"]
mod push_delegate_r56_support;
use push_delegate_r56_support::*;
use std::fs;
use std::path::PathBuf;

fn human_toml(fx: &Fx) -> PathBuf {
    fx.home.path().join(".fde/push-human.toml")
}

fn ensure_fde_dir(fx: &Fx) {
    fs::create_dir_all(fx.home.path().join(".fde")).unwrap();
}

fn assert_refused(fx: &Fx) {
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    let code = o.status.code().unwrap_or(-1);
    assert!(code != 0, "must refuse (exit non-zero): {}", text(&o));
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

/// Remove whatever sits at push-human.toml and assert the same fixture grants.
fn control_grants_without_human_file(fx: &Fx) {
    let p = human_toml(fx);
    if let Ok(m) = fs::symlink_metadata(&p) {
        if m.is_dir() {
            fs::remove_dir_all(&p).unwrap();
        } else {
            fs::remove_file(&p).unwrap();
        }
    }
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
fn push_human_toml_human_refuses_despite_valid_push_toml() {
    let fx = fixture(Some(&remotes_toml("push = \"delegated\"\n")));
    ensure_fde_dir(&fx);
    fs::write(human_toml(&fx), "push = \"human\"\n").unwrap();
    assert_refused(&fx);
    control_grants_without_human_file(&fx);
}

#[test]
fn push_human_toml_human_refuses_when_push_toml_has_no_push_key() {
    let fx = fixture(Some(&remotes_toml("")));
    ensure_fde_dir(&fx);
    fs::write(human_toml(&fx), "push = \"human\"\n").unwrap();
    assert_refused(&fx);
    control_grants_without_human_file(&fx);
}

#[test]
fn absent_push_human_toml_grants_as_before() {
    let fx = fixture(Some(&remotes_toml("")));
    assert!(!human_toml(&fx).exists());
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(fx.grant_files().len(), 1, "{}", text(&o));
}

#[test]
fn broken_toml_push_human_is_undetermined_and_refuses() {
    let fx = fixture(Some(&remotes_toml("")));
    ensure_fde_dir(&fx);
    fs::write(human_toml(&fx), "push = = [[ not toml\n").unwrap();
    assert_refused(&fx);
    control_grants_without_human_file(&fx);
}

#[test]
fn directory_push_human_is_undetermined_and_refuses() {
    let fx = fixture(Some(&remotes_toml("")));
    fs::create_dir_all(human_toml(&fx)).unwrap();
    assert_refused(&fx);
    control_grants_without_human_file(&fx);
}

#[test]
fn symlink_push_human_is_undetermined_and_refuses() {
    let fx = fixture(Some(&remotes_toml("")));
    ensure_fde_dir(&fx);
    // Target is an ordinary harmless file: the symlink itself must be refused.
    let target = fx.aux.path().join("elsewhere.toml");
    fs::write(&target, "# no override here\n").unwrap();
    std::os::unix::fs::symlink(&target, human_toml(&fx)).unwrap();
    assert_refused(&fx);
    control_grants_without_human_file(&fx);
}

#[test]
fn oversized_push_human_is_undetermined_and_refuses() {
    let fx = fixture(Some(&remotes_toml("")));
    ensure_fde_dir(&fx);
    // Valid TOML (a comment) just over 64 KiB.
    let mut body = String::from("# ");
    body.push_str(&"x".repeat(64 * 1024 + 16));
    body.push('\n');
    fs::write(human_toml(&fx), body).unwrap();
    assert_refused(&fx);
    control_grants_without_human_file(&fx);
}

#[test]
fn push_toml_human_still_refuses_without_push_human_toml() {
    let fx = fixture(Some(&remotes_toml("push = \"human\"\n")));
    assert!(!human_toml(&fx).exists());
    assert_refused(&fx);
    // Control: flip push.toml to delegated on the same fixture.
    fs::write(
        fx.home.path().join(".fde/push.toml"),
        remotes_toml("push = \"delegated\"\n"),
    )
    .unwrap();
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "control: {}", text(&o));
    assert_eq!(fx.grant_files().len(), 1);
}
