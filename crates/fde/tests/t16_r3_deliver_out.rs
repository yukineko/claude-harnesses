// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-t16: `fde deliver --out DIR` creates DIR (one level) when its
//! parent exists, checks placement BEFORE creating, never leaves a DIR it made
//! behind when the write fails, and refuses (creating nothing) otherwise.
//! Run: `cargo test -p fde --test t16_r3_deliver_out` (default build) and
//! `cargo test -p fde --features test-fault --test t16_r3_deliver_out` (fault
//! injection `FDE_TEST_FAIL_DELIVER_WRITE=1`).

mod common;
mod deliver_support;

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use common::{code, show, stderr};
use deliver_support::*;

const FAULT_ENV: [(&str, &str); 1] = [("FDE_TEST_FAIL_DELIVER_WRITE", "1")];

fn complete() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "complete human target");
    fx.settle();
    fx
}

/// A refusal that must leave target and state byte-identical.
fn assert_refused_untouched(fx: &Fx, out: &Path, want: i32, what: &str) -> std::process::Output {
    let (root_before, state_before) = (snap(&fx.root), snap(&fx.state));
    let o = fx.deliver(out);
    assert_refused(&o, want, what);
    assert_eq!(snap(&fx.root), root_before, "{what}: target unchanged");
    assert_eq!(snap(&fx.state), state_before, "{what}: state unchanged");
    o
}

// ------------------------------------------------------- acceptance 1: creates

#[test]
fn missing_dir_with_existing_parent_is_created_and_three_documents_written() {
    let fx = complete();
    let holder = out_dir();
    let nope = holder.path.join("new-out");
    assert!(!nope.exists(), "premise: DIR does not exist");
    let o = fx.deliver(&nope);
    assert_ok_three(&o, &nope);
    assert!(nope.is_dir(), "DIR was created");
    assert_eq!(
        names_in(&nope),
        {
            let mut v: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
            v.sort();
            v
        },
        "exactly the three delivery documents"
    );
    assert_eq!(
        names_in(&holder.path),
        vec!["new-out".to_string()],
        "only one level was created"
    );
}

// ------------------------------------------------------ acceptance 2: no parent

#[test]
fn missing_parent_is_refused_nothing_created_and_stderr_says_mkdir_p() {
    let fx = complete();
    let holder = out_dir();
    let missing_parent = holder.path.join("no-such-parent");
    let nope = missing_parent.join("out");
    let o = assert_refused_untouched(&fx, &nope, 1, "out and its parent are missing");
    assert!(!missing_parent.exists(), "the parent must not be created");
    assert!(!nope.exists(), "DIR must not be created");
    assert_empty_dir(&holder.path, "holder");
    let e = stderr(&o);
    assert!(
        e.contains("mkdir -p"),
        "stderr names `mkdir -p`: {}",
        show(&o)
    );
    assert!(
        e.contains(nope.to_str().unwrap()),
        "stderr names the DIR path {nope:?}: {}",
        show(&o)
    );
}

// ------------------------------------------------- acceptance 3: placement check

#[test]
fn new_dir_directly_inside_the_target_is_refused_and_not_created() {
    let fx = complete();
    let nope = fx.root.join("new-out");
    assert_refused_untouched(&fx, &nope, 1, "new DIR inside target");
    assert!(!nope.exists(), "DIR must not be created inside the target");
}

#[test]
fn new_dir_directly_inside_the_state_dir_is_refused_and_not_created() {
    let fx = complete();
    let nope = fx.state.join("new-out");
    assert_refused_untouched(&fx, &nope, 1, "new DIR inside state dir");
    assert!(
        !nope.exists(),
        "DIR must not be created inside the state dir"
    );
}

#[test]
fn new_dir_under_a_symlinked_parent_pointing_into_the_target_is_refused() {
    let fx = complete();
    let sub = fx.root.join("deliveries");
    fs::create_dir(&sub).unwrap();
    let holder = out_dir();
    let link = holder.path.join("link");
    symlink(&sub, &link).unwrap();
    let nope = link.join("new-out");
    assert_refused_untouched(&fx, &nope, 1, "parent symlink into target");
    assert!(
        !sub.join("new-out").exists(),
        "nothing created in the target"
    );
    assert_empty_dir(&sub, "symlink destination in target");
}

#[test]
fn new_dir_under_a_symlinked_parent_pointing_into_the_state_dir_is_refused() {
    let fx = complete();
    let sub = fx.state.join("deliveries");
    fs::create_dir(&sub).unwrap();
    let holder = out_dir();
    let link = holder.path.join("link");
    symlink(&sub, &link).unwrap();
    let nope = link.join("new-out");
    assert_refused_untouched(&fx, &nope, 1, "parent symlink into state dir");
    assert_empty_dir(&sub, "symlink destination in state dir");
}

#[test]
fn new_dir_reaching_the_target_through_dotdot_is_refused() {
    let fx = complete();
    let holder = out_dir();
    // parent = <holder>/x/.. canonicalizes to holder, which is fine; use the
    // target itself spelled through `..` instead.
    let via = fx
        .root
        .join("..")
        .join(fx.root.file_name().unwrap())
        .join("new-out");
    assert_refused_untouched(&fx, &via, 1, "new DIR via dotdot into target");
    assert!(
        !fx.root.join("new-out").exists(),
        "nothing created in the target"
    );
    assert_empty_dir(&holder.path, "holder");
}

// ----------------------------------------------------- acceptance 4: dangling

#[test]
fn dangling_symlink_as_dir_is_refused_nothing_created_and_stderr_names_it() {
    let fx = complete();
    let holder = out_dir();
    let ghost = holder.path.join("ghost");
    let link = holder.path.join("link");
    symlink(&ghost, &link).unwrap();
    assert!(!ghost.exists(), "premise: dangling");
    let o = assert_refused_untouched(&fx, &link, 1, "DIR is a dangling symlink");
    assert!(!ghost.exists(), "the link target must not be created");
    assert_eq!(
        fs::read_link(&link).unwrap(),
        ghost,
        "the link is left as is"
    );
    assert_eq!(
        names_in(&holder.path),
        vec!["link".to_string()],
        "nothing else created"
    );
    assert!(
        stderr(&o).contains(link.to_str().unwrap()),
        "stderr names the DIR path {link:?}: {}",
        show(&o)
    );
}

// ------------------------------------------- acceptance 5: write failure (fault)

#[test]
#[cfg_attr(not(feature = "test-fault"), ignore = "needs --features test-fault")]
fn write_failure_after_creating_dir_exits_1_and_removes_the_dir_it_made() {
    let fx = complete();
    let holder = out_dir();
    let nope = holder.path.join("new-out");
    let (root_before, state_before) = (snap(&fx.root), snap(&fx.state));
    let o = fx.deliver_with(&fx.root, &[], &nope, &FAULT_ENV);
    assert_refused(&o, 1, "injected write failure after creating DIR");
    assert!(
        !nope.exists(),
        "the DIR this run created must be removed: {}",
        show(&o)
    );
    assert_empty_dir(&holder.path, "holder");
    assert_eq!(snap(&fx.root), root_before, "target unchanged");
    assert_eq!(snap(&fx.state), state_before, "state unchanged");
}

#[test]
#[cfg_attr(not(feature = "test-fault"), ignore = "needs --features test-fault")]
fn write_failure_into_a_preexisting_dir_keeps_that_dir() {
    let fx = complete();
    let od = out_dir();
    assert!(od.path.is_dir(), "premise: DIR pre-exists");
    let o = fx.deliver_with(&fx.root, &[], &od.path, &FAULT_ENV);
    assert_refused(&o, 1, "injected write failure into existing DIR");
    assert!(
        od.path.is_dir(),
        "a DIR this run did not create must stay: {}",
        show(&o)
    );
    assert_empty_dir(&od.path, "existing DIR after failed write");
}

// ------------------------------- acceptance 6: no injection port in the default build

#[test]
#[cfg_attr(feature = "test-fault", ignore = "default build only")]
fn default_build_ignores_the_fault_env_for_a_new_dir() {
    let fx = complete();
    let holder = out_dir();
    let nope = holder.path.join("new-out");
    let o = fx.deliver_with(&fx.root, &[], &nope, &FAULT_ENV);
    assert_eq!(code(&o), Some(0), "{}", show(&o));
    assert_ok_three(&o, &nope);
}

#[test]
#[cfg_attr(feature = "test-fault", ignore = "default build only")]
fn default_build_ignores_the_fault_env_for_an_existing_dir() {
    let fx = complete();
    let od = out_dir();
    let o = fx.deliver_with(&fx.root, &[], &od.path, &FAULT_ENV);
    assert_eq!(code(&o), Some(0), "{}", show(&o));
    assert_ok_three(&o, &od.path);
}

// --------------------------------------------- unwritable parent: nothing created

#[test]
fn unwritable_parent_creates_nothing_and_does_not_succeed() {
    let fx = complete();
    let holder = out_dir();
    fs::set_permissions(&holder.path, fs::Permissions::from_mode(0o555)).unwrap();
    let probe = fs::write(holder.path.join("probe"), "x");
    let nope = holder.path.join("new-out");
    let o = fx.deliver(&nope);
    fs::set_permissions(&holder.path, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(
        probe.is_err(),
        "premise: a 0555 directory must refuse writes for this user"
    );
    assert_ne!(code(&o), Some(0), "{}", show(&o));
    assert!(!nope.exists(), "DIR must not exist: {}", show(&o));
    assert_empty_dir(&holder.path, "unwritable parent");
}
