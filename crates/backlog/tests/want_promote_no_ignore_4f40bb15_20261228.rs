#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 4f40bb15: `backlog want promote` (and the
//! `next --claim` auto-promotion) files the task through the ordinary
//! `backlog add --repro-test` path, which then tries to write the new id back
//! into the RED test's `#[ignore = "backlog RED..."]` attribute. A want's RED
//! (crates/fde/skills/loop/SKILL.md 3-1a, docs/specs/wants-list.md) is written
//! WITHOUT `#[ignore]`, so the write-back fails ("<id> IS filed, but the id
//! was NOT written back ... no id-less #[ignore = \"backlog RED...\"]
//! attribute"). The task is filed but the want stays `ready` with last_error,
//! and a later promote would file a duplicate.
//!
//! Tests:
//!   1. promote of a ready want whose RED test has NO #[ignore]: exit 0,
//!      exactly one `want:<ID>` task, want `queued`, no last_error.      (RED)
//!   2. a second promote does not file a duplicate.                      (RED)
//!   3. CONTROL: ordinary `add --repro-test` with an id-less
//!      `#[ignore = "backlog RED..."]` still writes the id back.   (passes today)
//!   4. fail-closed: .backlog dir unwritable -> non-zero, want still `ready`,
//!      never `queued`.                    (may pass today; guards the fix)
//!
//! DOES NOT PROVE: `next --claim` auto-promotion (only the explicit
//! `want promote` entrypoint is driven; the claim path is assumed to share
//! promote_task, which was read, not tested); that the write-back is skipped
//! for the right REASON (only that promote succeeds and nothing is
//! duplicated); that the test file is untouched by promote; behaviour with
//! several `--test` targets; test 4 only exercises one failure injection
//! (read-only .backlog dir; the precondition asserts the chmod took effect) and not tasks.toml write failures or lock failures;
//! that the tagged-task count is correct when the want store is hand-edited.
//! The fake `cargo` shim stands in for real cargo.
//!
//! Written by an independent test author, not the implementer.

mod common;
use common::*;

use std::os::unix::fs::PermissionsExt;

/// Fails (exit 101) while `marker` says `broken`, regardless of `--ignored`.
const FAKE_CARGO: &str = r#"#!/bin/bash
m="$(cat marker 2>/dev/null)"
ignored=0
after_dd=0
skip=0
for a in "$@"; do
  if [ "$skip" = 1 ]; then skip=0; continue; fi
  if [ "$after_dd" = 0 ]; then
    case "$a" in
      --) after_dd=1;;
      -p|--package|--test|--bin|--lib) skip=1;;
    esac
  else
    case "$a" in
      --ignored|--include-ignored) ignored=1;;
    esac
  fi
done
echo "running 1 test"
if [ "$m" = broken ]; then
  echo "test red_one ... FAILED"
  echo "test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out"
  exit 101
fi
echo "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
exit 0
"#;

const TEST_REL: &str = "crates/x/tests/red_one.rs";
const REPRO: &str = "cargo test -p x --test red_one";
const NO_IGNORE: &str = "#[test]\nfn red_one() {\n    panic!(\"bug\");\n}\n";
const WITH_IGNORE: &str =
    "#[test]\n#[ignore = \"backlog RED: x\"]\nfn red_one() {\n    panic!(\"bug\");\n}\n";

fn setup(tag: &str, test_body: &str) -> Fixture {
    let f = Fixture::new(tag);
    f.write_exec_shim("cargo", FAKE_CARGO);
    f.write("marker", "broken");
    f.write(TEST_REL, test_body);
    f.commit_paths(&["marker", TEST_REL], "test: RED repro");
    f
}

fn want(f: &Fixture, args: &[&str]) -> Out {
    let mut a = vec!["want"];
    a.extend_from_slice(args);
    f.run(&a)
}

fn ready_want(f: &Fixture, title: &str) -> String {
    let p = f.project();
    let o = want(f, &["add", "--title", title, "--project", &p]);
    assert_eq!(o.code, 0, "control: want add: {}", o.both());
    f.commit_paths(&[".backlog/wants.toml"], "wants");
    let l = want(f, &["list", "--project", &p]);
    let id = l
        .stdout
        .lines()
        .find(|x| x.contains(title))
        .and_then(|x| x.split('\t').next())
        .unwrap_or_else(|| panic!("no want {title:?}: {}", l.both()))
        .to_string();
    let o = want(f, &["ready", &id, "--repro-test", REPRO]);
    assert_eq!(o.code, 0, "control: want ready: {}", o.both());
    f.commit_paths(&[".backlog/wants.toml"], "ready");
    id
}

fn status(f: &Fixture, id: &str) -> String {
    let p = f.project();
    let l = want(f, &["list", "--project", &p]);
    l.stdout
        .lines()
        .find(|x| x.starts_with(id))
        .and_then(|x| x.split('\t').nth(1))
        .unwrap_or_else(|| panic!("want {id} not listed: {}", l.both()))
        .to_string()
}

fn tagged_count(f: &Fixture, id: &str) -> usize {
    let t = std::fs::read_to_string(f.tasks_path()).unwrap_or_default();
    t.matches(&format!("want:{id}")).count()
}

fn wants_text(f: &Fixture) -> String {
    std::fs::read_to_string(f.repo.join(".backlog/wants.toml")).unwrap_or_default()
}

#[test]
fn promote_ready_want_without_ignore_attribute_queues_it() {
    let f = setup("p4f40-1", NO_IGNORE);
    let id = ready_want(&f, "no ignore want");

    let o = want(&f, &["promote", &id]);
    assert_eq!(
        o.code,
        0,
        "promote of a want whose RED has no #[ignore] must succeed: {}",
        o.both()
    );
    assert_eq!(
        tagged_count(&f, &id),
        1,
        "exactly one want:{id} task: {}",
        std::fs::read_to_string(f.tasks_path()).unwrap_or_default()
    );
    assert_eq!(
        status(&f, &id),
        "queued",
        "want must be queued: {}",
        o.both()
    );
    assert!(
        !wants_text(&f).contains("last_error"),
        "no last_error expected: {}",
        wants_text(&f)
    );
}

#[test]
fn second_promote_does_not_file_a_duplicate() {
    let f = setup("p4f40-2", NO_IGNORE);
    let id = ready_want(&f, "no ignore dup want");

    let _first = want(&f, &["promote", &id]);
    let second = want(&f, &["promote", &id]);
    assert_eq!(
        tagged_count(&f, &id),
        1,
        "second promote must not file a duplicate: {}",
        second.both()
    );
    assert_eq!(status(&f, &id), "queued", "{}", second.both());
}

#[test]
fn control_add_still_writes_id_back_to_idless_ignore() {
    let f = setup("p4f40-3", WITH_IGNORE);
    let p = f.project();
    let o = f.run(&[
        "add",
        "--title",
        "t",
        "--project",
        &p,
        "--repro-test",
        &format!("{REPRO} -- --include-ignored"),
    ]);
    assert_eq!(o.code, 0, "control: add succeeds: {}", o.both());
    let id = parse_added(&o.stdout);
    let body = std::fs::read_to_string(f.repo.join(TEST_REL)).unwrap();
    assert!(
        body.contains(&format!("RED({id})")),
        "ordinary add must still write the id back: {body}"
    );
}

#[test]
fn undetermined_store_write_is_nonzero_and_leaves_want_unchanged() {
    let f = setup("p4f40-4", NO_IGNORE);
    let id = ready_want(&f, "unwritable store want");
    let wp = f.repo.join(".backlog/wants.toml");
    let bd = f.repo.join(".backlog");
    let before = std::fs::read_to_string(&wp).unwrap();
    std::fs::set_permissions(&bd, std::fs::Permissions::from_mode(0o555)).unwrap();
    let probe = std::fs::File::create(bd.join("probe-unwritable"));
    assert!(
        probe.is_err(),
        "precondition: .backlog must be unwritable (running as root?)"
    );

    let o = want(&f, &["promote", &id]);
    std::fs::set_permissions(&bd, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(
        o.code,
        0,
        "undetermined write must be non-zero: {}",
        o.both()
    );
    assert_eq!(
        std::fs::read_to_string(&wp).unwrap(),
        before,
        "want unchanged"
    );
    assert_eq!(status(&f, &id), "ready", "never queued: {}", o.both());
}
