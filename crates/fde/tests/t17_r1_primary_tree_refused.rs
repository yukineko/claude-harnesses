// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t17 R1: `fde begin` / `fde intake` refuse (exit 1, nothing registered,
//! nothing claimed) a target that is the PRIMARY working tree of a repo that
//! has at least one linked worktree. A primary with no linked worktree, and a
//! linked worktree, register as before. Undeterminable = exit 2.
//!
//! Written by an independent test author (CLAUDE.md 2(a)); the implementer
//! must match this contract, not edit these tests to pass. Spec:
//! fde-t17 R1 acceptance 1-8 (assumption A3: `.git/worktrees` absent = zero
//! linked worktrees).

mod common;
mod stage3_p8_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;

use common::{code, git, show, snapshot_files, stderr, stdout, Engagement};
use stage3_p8_support::{run, typed_engagement, Stub, TASK};

/// Add one real linked worktree to the engagement's primary tree; returns its path.
fn add_linked_worktree(e: &Engagement) -> std::path::PathBuf {
    let holder = e.root().with_file_name(format!(
        "{}-wt",
        e.root().file_name().unwrap().to_string_lossy()
    ));
    git(
        e.root(),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "t17-wt",
            holder.to_str().unwrap(),
        ],
    );
    holder.canonicalize().unwrap()
}

fn has_registration_files(e: &Engagement) -> bool {
    snapshot_files(&e.state.path).keys().any(|k| {
        let n = k.file_name().map(|n| n.to_string_lossy().into_owned());
        matches!(n.as_deref(), Some("registration.json") | Some("owner.json"))
    })
}

fn both(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
}

fn assert_refused_primary(e: &Engagement, out: &Output, what: &str) {
    assert_eq!(code(out), Some(1), "{what}: must be refused: {}", show(out));
    let text = both(out);
    assert!(
        text.contains(e.root().to_str().unwrap()),
        "{what}: the message must quote the root path verbatim: {text}"
    );
    assert!(
        text.contains("worktree"),
        "{what}: the message must tell the user to target a linked worktree: {text}"
    );
    assert!(
        !has_registration_files(e),
        "{what}: nothing may be registered (no registration.json / owner.json)"
    );
}

fn intake(e: &Engagement, s: &Stub, cwd: &Path, extra: &[&str]) -> Output {
    let mut a = vec!["intake", "--task", TASK, "--spec", e.spec_str()];
    a.extend_from_slice(extra);
    run(s, true, cwd, &e.state.path, &a)
}

#[test]
fn begin_with_explicit_primary_target_is_refused() {
    let e = Engagement::new(&[("R1", "first")]);
    add_linked_worktree(&e);
    let out = e.fde_in(
        std::path::Path::new("/"),
        &["begin", "--spec", e.spec_str(), e.root().to_str().unwrap()],
    );
    assert_refused_primary(&e, &out, "explicit target");
}

#[test]
fn begin_with_target_omitted_and_cwd_primary_gives_the_same_refusal() {
    let e = Engagement::new(&[("R1", "first")]);
    add_linked_worktree(&e);
    let explicit = e.fde_in(
        std::path::Path::new("/"),
        &["begin", "--spec", e.spec_str(), e.root().to_str().unwrap()],
    );
    let omitted = e.fde(&["begin", "--spec", e.spec_str()]);
    assert_refused_primary(&e, &omitted, "target omitted");
    assert_eq!(
        both(&omitted),
        both(&explicit),
        "omitted and explicit target must produce the same message"
    );
}

#[test]
fn intake_on_primary_is_refused_and_backlog_is_never_called() {
    let e = typed_engagement(&[("R1", "first")]);
    add_linked_worktree(&e);
    let s = Stub::new();
    s.next_returns(TASK);

    let explicit = intake(
        &e,
        &s,
        std::path::Path::new("/"),
        &[e.root().to_str().unwrap()],
    );
    assert_refused_primary(&e, &explicit, "intake explicit target");
    let omitted = intake(&e, &s, e.root(), &[]);
    assert_refused_primary(&e, &omitted, "intake target omitted");

    assert!(
        s.calls_of("next").is_empty() && s.claimed().is_empty(),
        "the check must run BEFORE any backlog claim: calls={:?}",
        s.calls()
    );
}

#[test]
fn primary_without_linked_worktrees_still_registers() {
    let e = Engagement::new(&[("R1", "first")]);
    let out = e.fde(&["begin", "--spec", e.spec_str()]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(has_registration_files(&e));
}

#[test]
fn primary_with_empty_git_worktrees_dir_still_registers() {
    let e = Engagement::new(&[("R1", "first")]);
    fs::create_dir_all(e.root().join(".git").join("worktrees")).unwrap();
    let out = e.fde(&["begin", "--spec", e.spec_str()]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
}

#[test]
fn linked_worktree_still_registers() {
    let e = Engagement::new(&[("R1", "first")]);
    let wt = add_linked_worktree(&e);
    let out = e.fde_in(&wt, &["begin", "--spec", e.spec_str()]);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    assert!(has_registration_files(&e));
}

#[test]
fn unreadable_git_worktrees_dir_is_undeterminable_exit_2_for_begin_and_intake() {
    let e = typed_engagement(&[("R1", "first")]);
    let wtdir = e.root().join(".git").join("worktrees");
    fs::create_dir_all(wtdir.join("x")).unwrap();
    fs::set_permissions(&wtdir, fs::Permissions::from_mode(0o000)).unwrap();
    if fs::read_dir(&wtdir).is_ok() {
        fs::set_permissions(&wtdir, fs::Permissions::from_mode(0o755)).unwrap();
        panic!(
            "mode 000 did not make the dir unreadable (running as root?): cannot fixture this case"
        );
    }
    let s = Stub::new();
    s.next_returns(TASK);
    let b = e.fde(&["begin", "--spec", e.spec_str()]);
    let i = intake(&e, &s, e.root(), &[]);
    let registered = has_registration_files(&e);
    let nexts = s.calls_of("next");
    fs::set_permissions(&wtdir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(code(&b), Some(2), "begin: {}", show(&b));
    assert_eq!(code(&i), Some(2), "intake: {}", show(&i));
    assert!(!registered, "nothing may be registered");
    assert!(nexts.is_empty(), "nothing may be claimed: {nexts:?}");
}

#[test]
fn non_directory_entries_in_git_worktrees_are_undeterminable() {
    for (label, make) in [("regular file", 0), ("broken symlink", 1)] {
        let e = typed_engagement(&[("R1", "first")]);
        let wtdir = e.root().join(".git").join("worktrees");
        fs::create_dir_all(&wtdir).unwrap();
        if make == 0 {
            fs::write(wtdir.join("junk"), "x").unwrap();
        } else {
            std::os::unix::fs::symlink("/nonexistent-t17-target", wtdir.join("dangling")).unwrap();
        }
        let s = Stub::new();
        s.next_returns(TASK);
        let b = e.fde(&["begin", "--spec", e.spec_str()]);
        assert_eq!(code(&b), Some(2), "begin with {label}: {}", show(&b));
        let i = intake(&e, &s, e.root(), &[]);
        assert_eq!(code(&i), Some(2), "intake with {label}: {}", show(&i));
        assert!(!has_registration_files(&e), "{label}: nothing registered");
        assert!(s.calls_of("next").is_empty(), "{label}: nothing claimed");
    }
}

#[test]
fn stale_unpruned_worktree_entry_counts_as_one_and_is_refused() {
    let e = Engagement::new(&[("R1", "first")]);
    let wt = add_linked_worktree(&e);
    // Make the entry stale without `git worktree prune`: remove the worktree dir.
    fs::remove_dir_all(&wt).unwrap();
    let entries = fs::read_dir(e.root().join(".git").join("worktrees"))
        .unwrap()
        .count();
    assert_eq!(entries, 1, "fixture: one stale, unpruned entry");
    let out = e.fde(&["begin", "--spec", e.spec_str()]);
    assert_refused_primary(&e, &out, "stale entry");
}
