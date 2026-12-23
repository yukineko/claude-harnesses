// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 216df6c4: `fde deliver` also writes the ratified spec, the trace and
//! (delegated) the verdict to `<target root>/docs/specs/fde/<spec-id>/`, and
//! writes to no other repository.
//! Run: `cargo test -p fde --test deliver_writes_target_specs_216df6c4_20261223`.
//!
//! Written by the test author, not the implementer (CLAUDE.md section 2(a)).
//! `<spec-id>` is `[spec] id` of the ratified spec TOML.

mod common;
mod deliver_support;

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use common::{git, TempRepo};
use deliver_support::*;

fn spec_id(fx: &Fx) -> String {
    let doc: toml::Table = toml::from_str(&fs::read_to_string(&fx.spec).unwrap()).unwrap();
    doc["spec"]["id"].as_str().unwrap().to_string()
}

fn repo_dir(fx: &Fx) -> PathBuf {
    fx.root.join("docs/specs/fde").join(spec_id(fx))
}

fn commit_all(root: &Path, msg: &str) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", msg]);
}

fn status(root: &Path) -> String {
    git(root, &["status", "--porcelain", "--untracked-files=all"])
}

fn finished_human() -> Fx {
    let fx = Fx::human(&std_spec());
    fx.complete();
    fx.assert_report(0, "premise: complete");
    fx
}

#[test]
#[ignore = "RED(216df6c4): deliver does not write docs/specs/fde into the target yet"]
fn human_ratified_deliver_writes_spec_and_trace_and_no_verdict() {
    let fx = finished_human();
    let head = fx.head();
    let od = out_dir();
    assert_ok_three(&fx.deliver(&od.path), &od.path);

    let dir = repo_dir(&fx);
    assert!(dir.is_dir(), "{} must exist", dir.display());
    assert_eq!(names_in(&dir), vec!["spec.toml", "traceability.csv"]);
    assert_eq!(
        fs::read(dir.join("spec.toml")).unwrap(),
        fs::read(&fx.spec).unwrap()
    );
    assert_eq!(
        fs::read(dir.join("traceability.csv")).unwrap(),
        fs::read(od.path.join("traceability.csv")).unwrap()
    );
    assert_eq!(fx.head(), head, "deliver does not commit");
    let rel = format!("docs/specs/fde/{}", spec_id(&fx));
    let st = status(&fx.root);
    let mut lines: Vec<&str> = st.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        vec![
            format!("?? {rel}/spec.toml"),
            format!("?? {rel}/traceability.csv")
        ],
        "the target work tree is left dirty with exactly the new files"
    );
}

#[test]
#[ignore = "RED(216df6c4): deliver does not write docs/specs/fde into the target yet"]
fn delegated_deliver_also_writes_the_verdict_used_to_ratify() {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fx.assert_report(0, "premise: complete");
    let od = out_dir();
    assert_ok_three(&fx.deliver(&od.path), &od.path);

    let dir = repo_dir(&fx);
    assert!(dir.is_dir(), "{} must exist", dir.display());
    assert_eq!(
        names_in(&dir),
        vec!["spec.toml", "traceability.csv", "verdict.json"]
    );
    assert_eq!(
        fs::read(dir.join("spec.toml")).unwrap(),
        fs::read(&fx.spec).unwrap()
    );
    assert_eq!(
        fs::read(dir.join("traceability.csv")).unwrap(),
        fs::read(od.path.join("traceability.csv")).unwrap()
    );
    // The state dir keeps a verbatim copy of the accepted verdict.
    assert_eq!(
        fs::read(dir.join("verdict.json")).unwrap(),
        fs::read(fx.target_dir().join("ratify-verdict.json")).unwrap()
    );
    let main = main_worktree_of(&fx);
    assert_ne!(main, fx.root, "premise: the target is a linked worktree");
    assert!(
        !main.join("docs/specs/fde").exists(),
        "only the run's target root is written, not the main worktree"
    );
}

#[test]
#[ignore = "RED(216df6c4): deliver does not write docs/specs/fde into the target yet"]
fn no_other_repository_is_written() {
    let fx = finished_human();
    let out_repo = TempRepo::new();
    let cwd_repo = TempRepo::new();
    let out = out_repo.root.join("out");
    fs::create_dir(&out).unwrap();
    let target = fx.root.to_str().unwrap().to_string();
    assert_ok_three(
        &fx.deliver_with(&cwd_repo.root, &[&target], &out, &[]),
        &out,
    );

    assert!(repo_dir(&fx).join("spec.toml").is_file(), "target written");
    for other in [&out_repo.root, &cwd_repo.root] {
        assert!(
            !other.join("docs/specs/fde").exists(),
            "{} must not get docs/specs/fde",
            other.display()
        );
    }
    assert!(!out.join("docs").exists(), "nothing extra under --out");
    assert_eq!(status(&cwd_repo.root), "");
    assert_eq!(
        status(&out_repo.root).lines().count(),
        3,
        "only the three --out documents"
    );
}

/// One committed file under the spec's directory differs from what deliver
/// would write: exit 1, nothing written anywhere. Committed, so that the
/// dirty-tree refusal cannot be the reason.
fn conflict(name: &str) {
    let fx = finished_human();
    let dir = repo_dir(&fx);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join(name), b"someone else's content\n").unwrap();
    commit_all(&fx.root, "pre-existing file");
    fx.assert_report(0, "premise: still complete");
    assert_eq!(status(&fx.root), "", "premise: clean");

    let od = out_dir();
    let o = fx.deliver(&od.path);
    assert_refused(&o, 1, "conflicting file in the target");
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(err.contains(name), "stderr names the file: {err}");
    assert_empty_dir(&od.path, "conflict in the target");
    assert_eq!(names_in(&dir), vec![name], "no other file is added");
    assert_eq!(
        fs::read(dir.join(name)).unwrap(),
        b"someone else's content\n"
    );
    assert_eq!(status(&fx.root), "");
}

#[test]
#[ignore = "RED(216df6c4): deliver does not check docs/specs/fde for conflicts yet"]
fn a_different_spec_toml_in_the_target_is_exit_1_and_nothing_is_written() {
    conflict("spec.toml");
}

#[test]
#[ignore = "RED(216df6c4): deliver does not check docs/specs/fde for conflicts yet"]
fn a_different_traceability_csv_in_the_target_is_exit_1_and_nothing_is_written() {
    conflict("traceability.csv");
}

#[test]
#[ignore = "RED(216df6c4): deliver does not write docs/specs/fde into the target yet"]
fn identical_files_in_the_target_succeed_and_are_not_rewritten() {
    let fx = finished_human();
    let first = out_dir();
    assert_ok_three(&fx.deliver(&first.path), &first.path);
    let dir = repo_dir(&fx);
    assert!(dir.is_dir(), "{} must exist", dir.display());
    commit_all(&fx.root, "record the delivery");
    fx.assert_report(0, "premise: still complete after the commit");
    let stat = |n: &str| {
        let m = fs::metadata(dir.join(n)).unwrap();
        (m.ino(), m.mtime(), m.mtime_nsec())
    };
    let before = (stat("spec.toml"), stat("traceability.csv"), snap(&dir));

    let second = out_dir();
    assert_ok_three(&fx.deliver(&second.path), &second.path);
    assert_eq!(
        (stat("spec.toml"), stat("traceability.csv"), snap(&dir)),
        before
    );
    assert_eq!(status(&fx.root), "");
}

#[test]
#[ignore = "RED(216df6c4): deliver does not write docs/specs/fde into the target yet"]
fn an_unwritable_target_place_is_exit_2_and_out_stays_empty() {
    let fx = finished_human();
    let specs = fx.root.join("docs/specs");
    fs::create_dir_all(&specs).unwrap();
    fs::write(specs.join("keep.md"), b"keep\n").unwrap();
    commit_all(&fx.root, "docs/specs");
    fx.assert_report(0, "premise: still complete");

    fs::set_permissions(&specs, fs::Permissions::from_mode(0o500)).unwrap();
    let premise = fs::write(specs.join("probe"), b"x").is_err();
    let od = out_dir();
    let o = fx.deliver(&od.path);
    fs::set_permissions(&specs, fs::Permissions::from_mode(0o700)).unwrap();

    assert!(premise, "premise: the directory is not writable (not root)");
    assert_refused(&o, 2, "unwritable docs/specs");
    assert_empty_dir(&od.path, "unwritable target place");
    assert_eq!(names_in(&specs), vec!["keep.md"]);
}
