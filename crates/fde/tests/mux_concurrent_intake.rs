// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/fde-multiplex.md T5 / U2: do N concurrent `fde intake` runs on
//! the SAME target corrupt or lose state? (U2 was unmeasured.)
//!
//! Written by an independent test author (CLAUDE.md 2(a)). Each round: a fresh
//! typed target + fresh state dir + a stub `backlog` that hands out whichever
//! task id is asked for and logs each claim / unclaim as ONE append-only line
//! (single write, so the log itself cannot be torn by the race). N processes
//! with different task ids are released together by a barrier.
//!
//! Invariants asserted per round:
//! - every run exits 0 / 1 / 2 (no panic = 101, no signal) and its stderr has
//!   no "panicked" text;
//! - every `*.json` under the state dir parses (no partial write);
//! - exactly one intake wins (the target can hold only one backlog link), the
//!   others refuse with nonzero and a stated reason;
//! - the recorded link (intake.json) names exactly the winning task, so the
//!   success is recorded once and not overwritten by a loser;
//! - claims still held (claimed minus unclaimed) are exactly the winner's: a
//!   loser must not leak a claim.
//! An absence of failures over K rounds is NOT proof of safety.

mod common;
mod stage3_p8_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::{Arc, Barrier};
use std::thread;

use common::{fde_bin, SESSION_ID_VAR, TEST_SESSION_ID};
use stage3_p8_support::{typed_engagement, Stub};

const ROUNDS: usize = 12;

fn install_stub(s: &Stub) {
    let script = format!(
        r#"#!/bin/sh
d="{d}"
if [ "$1" = "next" ]; then
  id=""
  prev=""
  for a in "$@"; do
    if [ "$prev" = "--id" ]; then id="$a"; fi
    prev="$a"
  done
  echo "$id" >> "$d/claimed.log"
  printf '{{"id": "%s", "title": "stub", "status": "pending", "hashkey": "hk-%s", "tags": []}}\n' "$id" "$id"
elif [ "$1" = "unclaim" ]; then
  echo "$2" >> "$d/released.log"
fi
exit 0
"#,
        d = s.dir.display()
    );
    let bin = s.dir.join("backlog");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
}

fn lines(p: &Path) -> Vec<String> {
    fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

fn json_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for ent in fs::read_dir(dir).unwrap() {
        let p = ent.unwrap().path();
        if p.is_dir() {
            json_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

fn round(n: usize, round_no: usize) {
    let e = typed_engagement(&[("R1", "first")]);
    let s = Stub::new();
    install_stub(&s);
    let ids: Vec<String> = (0..n).map(|i| format!("task-race{round_no}x{i}")).collect();
    let barrier = Arc::new(Barrier::new(n));
    let path = format!("{}:/usr/bin:/bin", s.dir.display());
    let mut hs = Vec::new();
    for id in &ids {
        let (id, b, path) = (id.clone(), barrier.clone(), path.clone());
        let (root, state, spec, home) = (
            e.root().to_path_buf(),
            e.state.path.clone(),
            e.spec_str().to_owned(),
            s.home.path().to_path_buf(),
        );
        hs.push(thread::spawn(move || -> Output {
            let mut c = Command::new(fde_bin());
            c.current_dir(&root)
                .args(["intake", "--task", &id, "--spec", &spec])
                .env("FDE_STATE_DIR", &state)
                .env("HOME", &home)
                .env("PATH", &path)
                .env(SESSION_ID_VAR, TEST_SESSION_ID);
            for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
                c.env_remove(v);
            }
            b.wait();
            c.output().expect("spawn fde")
        }));
    }
    let outs: Vec<Output> = hs.into_iter().map(|h| h.join().unwrap()).collect();

    let mut winners = Vec::new();
    for (id, o) in ids.iter().zip(&outs) {
        let code = o.status.code();
        let err = String::from_utf8_lossy(&o.stderr).into_owned();
        assert!(
            matches!(code, Some(0) | Some(1) | Some(2)),
            "round {round_no}: {id}: exit {code:?} (101 = panic, None = signal)\n{err}"
        );
        assert!(
            !err.contains("panicked"),
            "round {round_no}: {id}: panic text:\n{err}"
        );
        if code == Some(0) {
            winners.push(id.clone());
        } else {
            assert!(
                !err.trim().is_empty(),
                "round {round_no}: {id}: a refusal must state its reason"
            );
        }
    }

    let mut jf = Vec::new();
    json_files(&e.state.path, &mut jf);
    for f in &jf {
        let bytes = fs::read(f).unwrap();
        assert!(
            serde_json::from_slice::<serde_json::Value>(&bytes).is_ok(),
            "round {round_no}: state file does not parse: {} => {:?}",
            f.display(),
            String::from_utf8_lossy(&bytes)
        );
    }

    assert_eq!(
        winners.len(),
        1,
        "round {round_no}: exactly one intake may register the target; winners={winners:?} codes={:?}",
        outs.iter().map(|o| o.status.code()).collect::<Vec<_>>()
    );

    let link = jf
        .iter()
        .find(|p| p.file_name().is_some_and(|f| f == "intake.json"))
        .unwrap_or_else(|| panic!("round {round_no}: winner {winners:?} left no intake.json"));
    let v: serde_json::Value = serde_json::from_slice(&fs::read(link).unwrap()).unwrap();
    assert_eq!(
        v["task"].as_str(),
        Some(winners[0].as_str()),
        "round {round_no}: intake.json must record the winning task exactly once: {v}"
    );

    let mut held = lines(&s.dir.join("claimed.log"));
    for r in lines(&s.dir.join("released.log")) {
        if let Some(i) = held.iter().position(|c| *c == r) {
            held.remove(i);
        }
    }
    assert_eq!(
        held, winners,
        "round {round_no}: claims still held must be exactly the winner's (a loser leaked a claim)"
    );
}

#[test]
fn two_concurrent_intakes_on_one_target_do_not_corrupt_or_lose_state() {
    for r in 0..ROUNDS {
        round(2, r);
    }
}

#[test]
fn four_concurrent_intakes_on_one_target_do_not_corrupt_or_lose_state() {
    for r in 0..ROUNDS {
        round(4, 100 + r);
    }
}
