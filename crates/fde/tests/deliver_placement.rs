// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 of spec fde-deliver: WHERE `fde deliver` writes, and what it never touches.
//! Run: `cargo test -p fde --test deliver_placement`.
//!
//! Every refusal asserts the `fde deliver:` stderr prefix (clap's unknown
//! subcommand exits 2 without it) and is paired with a positive deliver in the
//! same fixture. The ledger is written directly.
//!
//! Not tested (spec: "report as unobserved"): a failure of only the 2nd or 3rd
//! write (and the deletion of the files this run created), because there is
//! no means here to fail one write after the pre-check passed.

mod common;
mod deliver_support;

use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::Path;

use common::{code, show, stderr, stdout};
use deliver_support::*;

fn complete() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "complete human target");
    fx.settle();
    fx
}

/// `--out PATH` must be refused (exit 1) and leave target and state intact.
fn assert_out_refused(fx: &Fx, path: &Path, what: &str) {
    let twin = out_dir();
    assert_ok_three(&fx.deliver(&twin.path), &twin.path);
    let (root_before, state_before) = (snap(&fx.root), snap(&fx.state));
    let o = fx.deliver(path);
    assert_refused(&o, 1, what);
    assert_eq!(
        snap(&fx.root),
        root_before,
        "{what}: target bytes unchanged"
    );
    assert_eq!(
        snap(&fx.state),
        state_before,
        "{what}: state bytes unchanged"
    );
}

/// Control (passes today): the fixture premises the tests below rely on.
#[test]
fn control_fixture_premises_hold() {
    let fx = complete();
    let od = out_dir();
    assert_empty_dir(&od.path, "fresh out dir");
    assert!(
        !od.path.starts_with(&fx.root) && !od.path.starts_with(&fx.state),
        "out is outside target and state"
    );
    fs::set_permissions(&od.path, fs::Permissions::from_mode(0o555)).unwrap();
    assert!(
        fs::write(od.path.join("probe"), "x").is_err(),
        "0555 refuses writes"
    );
    fs::set_permissions(&od.path, fs::Permissions::from_mode(0o755)).unwrap();
    let link = od.path.join("l");
    symlink(&fx.root, &link).unwrap();
    assert_eq!(fs::canonicalize(&link).unwrap(), fx.root);
    let rep = fx.report();
    assert_eq!(code(&rep), Some(0), "{}", show(&rep));
}

#[test]
fn empty_outside_dir_grows_by_exactly_three_files() {
    let fx = complete();
    let od = out_dir();
    assert_empty_dir(&od.path, "premise");
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    let mut want: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(names_in(&od.path), want, "no temp files, nothing else");
}

#[test]
fn out_equal_to_the_target_root_is_refused() {
    let fx = complete();
    assert_out_refused(&fx, &fx.root, "out = target root");
}

#[test]
fn out_inside_the_target_is_refused_and_nothing_is_created() {
    let fx = complete();
    let sub = fx.root.join("deliveries");
    fs::create_dir(&sub).unwrap();
    assert_out_refused(&fx, &sub, "out = target/subdir");
    assert_empty_dir(&sub, "target/subdir");
}

#[test]
fn out_symlink_pointing_into_the_target_is_refused() {
    let fx = complete();
    let sub = fx.root.join("deliveries");
    fs::create_dir(&sub).unwrap();
    let holder = out_dir();
    let link = holder.path.join("link");
    symlink(&sub, &link).unwrap();
    assert_out_refused(&fx, &link, "out = symlink into target");
    assert_empty_dir(&sub, "symlink destination in target");
}

#[test]
fn out_reaching_the_target_through_dotdot_is_refused() {
    let fx = complete();
    let sub = fx.root.join("deliveries");
    fs::create_dir(&sub).unwrap();
    let via_dotdot = fx.root.join("deliveries").join("..").join("deliveries");
    assert_out_refused(&fx, &via_dotdot, "out = target/deliveries/../deliveries");
    assert_empty_dir(&sub, "dotdot destination in target");
    let up = fx.root.join("deliveries").join("..");
    assert_out_refused(&fx, &up, "out = target/deliveries/..  (the root)");
}

/// macOS: `/System/Volumes/Data<path>` is another spelling of `<path>`.
#[cfg(target_os = "macos")]
#[test]
fn out_spelled_through_the_data_volume_into_the_target_or_state_is_refused() {
    use std::os::unix::fs::MetadataExt;
    let fx = complete();
    let into_target = fx.root.join("viaData");
    fs::create_dir(&into_target).unwrap();
    let into_state = fx.state.join("viaData");
    fs::create_dir(&into_state).unwrap();
    for (real, what) in [(&into_target, "target"), (&into_state, "state dir")] {
        let alias = std::path::PathBuf::from(format!("/System/Volumes/Data{}", real.display()));
        let (a, b) = (fs::metadata(&alias), fs::metadata(real));
        assert!(
            a.is_ok() && a.as_ref().unwrap().ino() == b.as_ref().unwrap().ino(),
            "premise: {alias:?} is the same directory as {real:?}"
        );
        assert_out_refused(
            &fx,
            &alias,
            &format!("out = /System/Volumes/Data spelling into the {what}"),
        );
        assert_empty_dir(real, what);
    }
}

#[test]
fn out_inside_the_fde_state_dir_is_refused() {
    let fx = complete();
    let inside = fx.state.join("targets-out");
    fs::create_dir(&inside).unwrap();
    assert_out_refused(&fx, &inside, "out = state dir child");
    assert_empty_dir(&inside, "state dir child");
    assert_out_refused(&fx, &fx.state, "out = the state dir itself");
}

#[test]
fn missing_out_directory_with_an_existing_parent_is_created() {
    // fde-t16 R3 (intentional change): a missing --out whose parent exists is
    // created (one level) and written to.
    let fx = complete();
    let holder = out_dir();
    let nope = holder.path.join("does-not-exist");
    let o = fx.deliver(&nope);
    assert_ok_three(&o, &nope);
    assert!(
        nope.is_dir(),
        "a missing --out with an existing parent is created"
    );
}

#[test]
fn missing_out_directory_without_a_parent_is_refused_and_not_created() {
    // fde-t16 R3 (intentional change): with no parent either, nothing is
    // created and stderr says how to make it.
    let fx = complete();
    let holder = out_dir();
    let parent = holder.path.join("no-parent");
    let nope = parent.join("does-not-exist");
    assert_out_refused(&fx, &nope, "out and its parent do not exist");
    assert!(!nope.exists(), "a missing --out must not be created");
    assert!(!parent.exists(), "a missing parent must not be created");
    let o = fx.deliver(&nope);
    assert!(stderr(&o).contains("mkdir -p"), "stderr: {}", show(&o));
}

#[test]
fn regular_file_as_out_is_refused_and_untouched() {
    let fx = complete();
    let holder = out_dir();
    let f = holder.path.join("a-file");
    fs::write(&f, "precious").unwrap();
    assert_out_refused(&fx, &f, "out is a regular file");
    assert_eq!(fs::read_to_string(&f).unwrap(), "precious");
}

// ------------------------------------------------------------ collisions

#[test]
fn foreign_report_is_never_overwritten_and_nothing_else_is_written() {
    let fx = complete();
    let twin = out_dir();
    assert_ok_three(&fx.deliver(&twin.path), &twin.path);
    let od = out_dir();
    let foreign = od.path.join("test-report.md");
    fs::write(&foreign, "someone else's report\n").unwrap();
    let unrelated = od.path.join("notes.txt");
    fs::write(&unrelated, "keep me").unwrap();
    let before = snap(&od.path);
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "foreign test-report.md");
    assert!(
        stderr(&o).contains(foreign.to_str().unwrap()),
        "stderr must name the colliding path: {}",
        show(&o)
    );
    assert_eq!(
        snap(&od.path),
        before,
        "foreign file, unrelated file unchanged; no other file created"
    );
}

#[test]
fn one_differing_file_blocks_the_rewrite_of_the_identical_ones() {
    let fx = complete();
    let od = out_dir();
    assert_ok_three(&fx.deliver(&od.path), &od.path);
    let csv = od.path.join("traceability.csv");
    let mut b = fs::read(&csv).unwrap();
    b.extend_from_slice(b"tampered");
    fs::write(&csv, &b).unwrap();
    let mtimes: Vec<_> = NAMES
        .iter()
        .map(|n| fs::metadata(od.path.join(n)).unwrap().modified().unwrap())
        .collect();
    let before = snap(&od.path);
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "traceability.csv differs");
    assert!(stderr(&o).contains(csv.to_str().unwrap()), "{}", show(&o));
    assert_eq!(
        snap(&od.path),
        before,
        "nothing rewritten, including the identical files"
    );
    let after: Vec<_> = NAMES
        .iter()
        .map(|n| fs::metadata(od.path.join(n)).unwrap().modified().unwrap())
        .collect();
    assert_eq!(mtimes, after, "identical files must not even be touched");
}

#[test]
fn symlink_in_place_of_a_document_is_refused_and_its_target_untouched() {
    let fx = complete();
    let twin = out_dir();
    assert_ok_three(&fx.deliver(&twin.path), &twin.path);
    let od = out_dir();
    let elsewhere = out_dir();
    let victim = elsewhere.path.join("victim.csv");
    fs::write(&victim, "not yours\n").unwrap();
    let link = od.path.join("traceability.csv");
    symlink(&victim, &link).unwrap();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "traceability.csv is a symlink");
    assert_eq!(fs::read_to_string(&victim).unwrap(), "not yours\n");
    assert_eq!(
        fs::read_link(&link).unwrap(),
        victim,
        "the symlink is left as it was"
    );
    assert_eq!(
        names_in(&od.path),
        vec!["traceability.csv".to_string()],
        "no other file created"
    );
}

#[test]
fn dangling_symlink_is_refused_and_not_followed() {
    let fx = complete();
    let od = out_dir();
    let elsewhere = out_dir();
    let ghost = elsewhere.path.join("ghost.md");
    let link = od.path.join("test-spec.md");
    symlink(&ghost, &link).unwrap();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "dangling symlink");
    assert!(!ghost.exists(), "the link target must not be created");
    assert_eq!(names_in(&od.path), vec!["test-spec.md".to_string()]);
}

#[test]
fn directory_in_place_of_a_document_is_refused() {
    let fx = complete();
    let od = out_dir();
    fs::create_dir(od.path.join("test-spec.md")).unwrap();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "test-spec.md is a directory");
    assert_eq!(
        names_in(&od.path),
        vec!["test-spec.md".to_string()],
        "no other file created"
    );
    assert!(od.path.join("test-spec.md").is_dir());
}

// ------------------------------------------------------------ idempotence

#[test]
fn second_identical_deliver_succeeds_and_does_not_touch_the_files() {
    let fx = complete();
    let od = out_dir();
    let unrelated = od.path.join("notes.txt");
    fs::write(&unrelated, "keep me").unwrap();
    let first = fx.deliver(&od.path);
    assert_ok_three(&first, &od.path);
    let stat = |p: &Path| {
        (
            fs::read(p).unwrap(),
            fs::metadata(p).unwrap().modified().unwrap(),
        )
    };
    let before: Vec<_> = NAMES.iter().map(|n| stat(&od.path.join(n))).collect();
    let unrelated_before = stat(&unrelated);
    std::thread::sleep(std::time::Duration::from_millis(50));
    let second = fx.deliver(&od.path);
    assert_ok_three(&second, &od.path);
    let after: Vec<_> = NAMES.iter().map(|n| stat(&od.path.join(n))).collect();
    assert_eq!(
        before, after,
        "bytes and mtime of the three files are those of the first run"
    );
    assert_eq!(
        unrelated_before,
        stat(&unrelated),
        "unrelated file untouched"
    );
    assert_eq!(stdout(&first), stdout(&second));
}

// ------------------------------------------------------------ write failure

#[test]
fn unwritable_out_dir_is_undetermined_exit_2_and_gets_nothing() {
    let fx = complete();
    let twin = out_dir();
    assert_ok_three(&fx.deliver(&twin.path), &twin.path);
    let od = out_dir();
    fs::set_permissions(&od.path, fs::Permissions::from_mode(0o555)).unwrap();
    let probe = fs::write(od.path.join("probe"), "x");
    assert!(
        probe.is_err(),
        "premise: a 0555 directory must refuse writes for this user"
    );
    let o = fx.deliver(&od.path);
    fs::set_permissions(&od.path, fs::Permissions::from_mode(0o755)).unwrap();
    assert_refused(&o, 2, "unwritable out dir");
    assert_empty_dir(&od.path, "unwritable out dir");
}

// ------------------------------------------------------------ nothing else changes

#[test]
fn deliver_changes_only_its_record_dir_and_neither_state_nor_the_report() {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    // fde-delegate-all R7/R10: no consent step (was `fx.accept()`); the first
    // report exit 0 also records the review entry (R8), so state is settled
    // before the snapshot below.
    fx.assert_review_waiting("nothing to confirm");
    fx.settle();
    let report_before = stdout(&fx.report());
    assert!(
        report_before.contains(DONE),
        "premise: report says {DONE:?}"
    );
    let (root_before, state_before) = (snap(&fx.root), snap(&fx.state));
    for n in ["ledger", "ratification.json", "registration.json"] {
        let p = if n == "ledger" { "evidence.json" } else { n };
        assert!(fx.target_dir().join(p).is_file(), "premise: {p} exists");
    }
    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_ok_three(&o, &od.path);
    // want 216df6c4: the one place deliver adds to the target is its own
    // record directory; everything else (tracked, untracked, .git) is as it was.
    let record = Path::new("docs/specs/fde/deliver-fixture");
    let (added, rest): (Vec<_>, Vec<_>) = snap(&fx.root)
        .into_iter()
        .partition(|(p, _)| p.starts_with(record));
    assert_eq!(
        rest.into_iter()
            .collect::<std::collections::BTreeMap<_, _>>(),
        root_before,
        "target files outside the record directory unchanged"
    );
    assert_eq!(
        added.into_iter().map(|(p, _)| p).collect::<Vec<_>>(),
        ["spec.toml", "traceability.csv", "verdict.json"].map(|n| record.join(n)),
        "exactly the record files were added"
    );
    assert_eq!(
        snap(&fx.state),
        state_before,
        "ledger, ratification, registration unchanged"
    );
    assert_eq!(
        stdout(&fx.report()),
        report_before,
        "fde report output unchanged"
    );
    assert_eq!(code(&fx.report()), Some(0));
}
