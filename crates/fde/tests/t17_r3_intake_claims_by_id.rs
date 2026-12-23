// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t17 R3 (fde side): `fde intake --task ID` claims exactly that task via
//! `backlog next --claim --id ID`, never via a bare `backlog next --claim`
//! (which hands out the queue head, whatever it is). The backlog side is
//! tested in crates/backlog/tests/t17_next_claim_by_id.rs.
//!
//! Written by an independent test author (CLAUDE.md 2(a)); the implementer
//! must match this contract, not edit these tests to pass. Spec: fde-t17 R3
//! acceptance 3, 4, 5.
//!
//! The stub `backlog` here models the real CLI's two behaviours: with
//! `--id X` it hands out X (or refuses with a reason when `refuse` exists in
//! its dir); without `--id` it hands out the queue head `HEAD_TASK`. Each
//! hand-out is logged to `claimed.log` (a claim taken = a lease created).

mod common;
mod stage3_p8_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use common::{code, parse_resolved, show, snapshot_files, stderr, Engagement};
use stage3_p8_support::{run, typed_engagement, Stub, HASHKEY, TASK};

const HEAD_TASK: &str = "task-head0000";

fn by_id_stub() -> Stub {
    let s = Stub::new();
    let script = format!(
        r#"#!/bin/sh
d="{d}"
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
echo "--" >> "$d/argv.log"
if [ "$1" = "next" ]; then
  id=""
  prev=""
  for a in "$@"; do
    if [ "$prev" = "--id" ]; then id="$a"; fi
    prev="$a"
  done
  if [ -n "$id" ]; then
    if [ -f "$d/refuse" ]; then
      echo "backlog: task $id cannot be claimed: not pending" >&2
      exit 1
    fi
    echo "$id" >> "$d/claimed.log"
  else
    id="{head}"
    echo "$id" >> "$d/claimed.log"
  fi
  printf '{{\n  "id": "%s",\n  "title": "stub task",\n  "status": "pending",\n  "hashkey": "{hk}",\n  "tags": []\n}}\n' "$id"
fi
exit 0
"#,
        d = s.dir.display(),
        head = HEAD_TASK,
        hk = HASHKEY,
    );
    let bin = s.dir.join("backlog");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    s
}

fn intake(e: &Engagement, s: &Stub) -> std::process::Output {
    run(
        s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    )
}

fn link_path(e: &Engagement) -> PathBuf {
    let (_r, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key).join("intake.json")
}

#[test]
fn intake_claims_the_requested_task_not_the_queue_head() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = by_id_stub();
    let out = intake(&e, &s);
    assert_eq!(code(&out), Some(0), "intake must succeed: {}", show(&out));

    let link: serde_json::Value =
        serde_json::from_slice(&fs::read(link_path(&e)).unwrap()).unwrap();
    assert_eq!(
        link["task"], TASK,
        "intake.json must name the requested task"
    );
    assert_eq!(
        s.claimed(),
        vec![TASK.to_owned()],
        "only the requested task may be claimed; the queue head must not be: calls={:?}",
        s.calls()
    );
    assert!(
        s.released().is_empty(),
        "nothing needs releasing when only the right task was claimed: {:?}",
        s.calls()
    );
}

#[test]
fn intake_calls_next_claim_with_id_and_never_without() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = by_id_stub();
    let out = intake(&e, &s);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let nexts = s.calls_of("next");
    assert!(!nexts.is_empty(), "intake must call `backlog next`");
    for c in &nexts {
        let has_claim = c.iter().any(|a| a == "--claim");
        let id_pos = c.iter().position(|a| a == "--id");
        assert!(has_claim, "every next call must claim: {c:?}");
        assert_eq!(
            id_pos.and_then(|i| c.get(i + 1)).map(String::as_str),
            Some(TASK),
            "every `next --claim` must be `--id {TASK}` (a bare claim takes the queue head): {c:?}"
        );
    }
}

#[test]
fn unclaimable_task_is_refused_exit_1_with_nothing_registered_or_claimed() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = by_id_stub();
    fs::write(s.dir.join("refuse"), "").unwrap();
    let before = snapshot_files(&e.state.path);
    let out = intake(&e, &s);
    assert_eq!(code(&out), Some(1), "unclaimable task: {}", show(&out));
    assert!(
        !stderr(&out).trim().is_empty(),
        "the refusal must state its reason: {}",
        show(&out)
    );
    assert_eq!(
        snapshot_files(&e.state.path),
        before,
        "nothing may be registered"
    );
    assert!(
        s.claimed().is_empty(),
        "no task may be claimed (neither the requested one nor the queue head): {:?}",
        s.calls()
    );
}
