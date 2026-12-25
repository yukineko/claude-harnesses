// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 33a86b1b (fde side): `fde intake --out-of-order <reason>` is passed
//! to `backlog next --claim --id`, and a backlog refusal stays a refusal.
//!
//! Proves (real `fde` binary, stub `backlog` that logs each argv entry):
//! - with the flag, every `next --claim` call gets `--out-of-order` followed by
//!   the reason as one argv entry (RED until fixed);
//! - without the flag, none is passed (regression guard);
//! - when backlog exits 1 naming a higher id, intake exits 1, registers
//!   nothing and shows that id (regression guard).
//!
//! Does not prove: the rank rule, the reason check or the record (backlog side:
//! crates/backlog/tests/next_claim_id_order_33a86b1b.rs), how a multi-line
//! reason travels, or the skill texts.

mod common;
mod stage3_p8_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Output;

use common::{code, show, snapshot_files, stderr, Engagement};
use stage3_p8_support::{run, typed_engagement, Stub, HASHKEY, TASK};

const HIGHER: &str = "task-higher111";

/// Hands out the `--id` task; refuses, naming `HIGHER`, when `refuse` exists.
fn stub() -> Stub {
    let s = Stub::new();
    let script = format!(
        r#"#!/bin/sh
d="{d}"
for a in "$@"; do printf '%s\n' "$a" >> "$d/argv.log"; done
echo "@@END@@" >> "$d/argv.log"
if [ "$1" = "next" ]; then
  if [ -f "$d/refuse" ]; then
    echo "backlog next --claim REFUSED: higher rank pending: {higher}" >&2
    exit 1
  fi
  printf '{{\n  "id": "{task}",\n  "title": "stub task",\n  "status": "pending",\n  "hashkey": "{hk}",\n  "tags": []\n}}\n'
fi
exit 0
"#,
        d = s.dir.display(),
        higher = HIGHER,
        task = TASK,
        hk = HASHKEY,
    );
    let bin = s.dir.join("backlog");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    s
}

/// The argv of every `backlog next ... --claim` call.
fn claim_calls(s: &Stub) -> Vec<Vec<String>> {
    let log = fs::read_to_string(s.dir.join("argv.log")).unwrap_or_default();
    log.split("@@END@@\n")
        .map(|c| c.lines().map(str::to_string).collect::<Vec<_>>())
        .filter(|c| c.first().is_some_and(|a| a == "next") && c.iter().any(|a| a == "--claim"))
        .collect()
}

fn intake(e: &Engagement, s: &Stub, extra: &[&str]) -> Output {
    let mut a = vec!["intake", "--task", TASK, "--spec", e.spec_str()];
    a.extend_from_slice(extra);
    run(s, true, e.root(), &e.state.path, &a)
}

/// Would prove: every `next --claim` call gets `--out-of-order` followed by the
/// reason as one argv entry, next to `--id <task>`.
/// Does not prove: that backlog accepts or records it (stub).
/// Pre-fix: fde rejects `--out-of-order` as an unknown argument (exit 2), so no
/// argv assert has been observed.
#[test]
fn out_of_order_reason_reaches_backlog_as_one_argument() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = stub();
    let reason = "the user named this task; do it first";
    let out = intake(&e, &s, &["--out-of-order", reason]);
    assert_eq!(code(&out), Some(0), "intake: {}", show(&out));
    let calls = claim_calls(&s);
    assert!(!calls.is_empty(), "intake must claim: {}", show(&out));
    for c in &calls {
        let i = c.iter().position(|a| a == "--out-of-order");
        assert_eq!(
            i.and_then(|i| c.get(i + 1)).map(String::as_str),
            Some(reason),
            "{c:?}"
        );
        assert!(
            c.windows(2).any(|w| w[0] == "--id" && w[1] == TASK),
            "{c:?}"
        );
    }
}

/// Regression guard (passes pre-fix). Proves: without the flag, intake claims
/// and passes no `--out-of-order`.
/// Does not prove: anything about backlog's refusal rule.
#[test]
fn without_the_flag_nothing_is_passed() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = stub();
    let out = intake(&e, &s, &[]);
    assert_eq!(code(&out), Some(0), "intake: {}", show(&out));
    let calls = claim_calls(&s);
    assert!(!calls.is_empty(), "intake must claim: {}", show(&out));
    assert!(
        calls.iter().flatten().all(|a| a != "--out-of-order"),
        "{calls:?}"
    );
}

/// Regression guard (passes pre-fix). Proves: a backlog exit 1 naming a higher
/// id makes intake exit 1, register nothing and show the id.
/// Does not prove: when backlog refuses (stub).
#[test]
fn backlog_refusal_registers_nothing_and_shows_the_higher_id() {
    let e = typed_engagement(&[("R1", "first")]);
    let s = stub();
    fs::write(s.dir.join("refuse"), "").unwrap();
    let before = snapshot_files(&e.state.path);
    let out = intake(&e, &s, &[]);
    assert_eq!(code(&out), Some(1), "refused claim: {}", show(&out));
    assert!(stderr(&out).contains(HIGHER), "{}", show(&out));
    assert_eq!(
        snapshot_files(&e.state.path),
        before,
        "nothing may be registered"
    );
}
