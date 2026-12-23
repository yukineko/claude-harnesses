// Integration-test file: unwrap/expect/panic are intended (workspace lints are production-only).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! R2 SUPPLEMENTARY process test (fde-parallel; NOT a CMD, NOT evidence):
//! it runs real `fde evidence` processes, which are refused inside the
//! sandbox of a CMD (SKILL.md nested-sandbox rule). Its exit code is reported
//! at the final confirmation. The proof of the lost-update property is the
//! unit test `state::tests::locked_update...`, which needs no sandbox.
//!
//! What it shows:
//!   1. 4 `fde evidence red` processes on one ratified target run their CMDs AT
//!      THE SAME TIME (each CMD waits for all 4 marker files; a lock held across
//!      CMD would serialize them and miss the barrier) and none of the 4
//!      recordings is lost; the same for `green`, ending at phase `report`.
//!   2. A recorder that finds `evidence.lock` held waits (does not exit within
//!      2 s) and, once the lock is released, records and exits 0.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use common::{code, fde_bin, show, stdout, Engagement};
use serde_json::Value;

const REQS: [(&str, &str); 4] = [
    ("R1", "first requirement"),
    ("R2", "second requirement"),
    ("R3", "third requirement"),
    ("R4", "fourth requirement"),
];

fn base_command(e: &Engagement, args: &[&str]) -> Command {
    let mut c = Command::new(fde_bin());
    c.current_dir(e.root())
        .args(args)
        .env("FDE_STATE_DIR", &e.state.path);
    for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        c.env_remove(v);
    }
    c
}

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = common::parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

/// The CMD of requirement `i`: touch marker `i`, poll until all 4 markers
/// exist (60 s bound). The string is IDENTICAL in the RED and the GREEN round
/// (fde requires GREEN to use the RED's CMD); the round is read from the file
/// `$CARGO_TARGET_DIR/round` that the test writes between rounds. RED round:
/// exit 1 on barrier success, exit 0 on timeout; GREEN round: the reverse. The
/// timeout code is the one fde REFUSES for that kind, so a failed barrier
/// fails the test loudly instead of recording.
fn barrier_cmd(i: usize) -> String {
    let checks: Vec<String> = (1..=4)
        .map(|j| format!("[ -e \"$CARGO_TARGET_DIR/m{j}\" ]"))
        .collect();
    format!(
        "r=$(cat \"$CARGO_TARGET_DIR/round\"); touch \"$CARGO_TARGET_DIR/m{i}\"; n=0; \
         while [ $n -lt 600 ]; do \
         if {}; then if [ \"$r\" = red ]; then exit 1; fi; exit 0; fi; \
         sleep 0.1; n=$((n+1)); done; \
         if [ \"$r\" = red ]; then exit 0; fi; exit 1",
        checks.join(" && ")
    )
}

/// Start the 4 recorders at once (a barrier in the test process) and wait.
fn round(e: &Engagement, kind: &str, markers: &Path) -> (Vec<Output>, Duration) {
    fs::create_dir_all(markers).unwrap();
    // Per-round state read by the (identical) CMD: stale markers removed, the
    // round named.
    for j in 1..=4 {
        let _ = fs::remove_file(markers.join(format!("m{j}")));
    }
    fs::write(markers.join("round"), kind).unwrap();
    let barrier = Arc::new(Barrier::new(5));
    let handles: Vec<_> = (1..=4)
        .map(|i| {
            let b = barrier.clone();
            let req = format!("R{i}");
            let cmd = barrier_cmd(i);
            let mut c = base_command(e, &["evidence", kind, "--req", &req, "--cmd", &cmd]);
            c.env("CARGO_TARGET_DIR", markers);
            std::thread::spawn(move || {
                b.wait();
                c.output().expect("spawn fde evidence")
            })
        })
        .collect();
    barrier.wait();
    let t0 = Instant::now();
    let outs: Vec<Output> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    (outs, t0.elapsed())
}

fn json_of(out: &Output) -> Value {
    serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|e| panic!("stdout must be one JSON object ({e}): {}", show(out)))
}

#[test]
fn four_concurrent_recorders_overlap_and_lose_nothing() {
    let e = Engagement::ratified(&REQS);
    let markers = e.spec_dir.path.join("red-markers");
    let (outs, took) = round(&e, "red", &markers);
    for (i, o) in outs.iter().enumerate() {
        assert_eq!(code(o), Some(0), "red R{} must record: {}", i + 1, show(o));
    }
    assert!(
        took < Duration::from_secs(20),
        "the 4 CMDs must run at the same time (well under the 60 s barrier bound): {took:?}"
    );

    let ledger_path = key_dir(&e).join("evidence.json");
    let ledger: Value = serde_json::from_str(&fs::read_to_string(&ledger_path).unwrap())
        .expect("the ledger must parse after concurrent recording");
    let records = ledger["records"].as_array().expect("ledger.records");
    assert_eq!(records.len(), 4, "exactly 4 records, none lost: {ledger}");

    let next = json_of(&e.fde(&["run", "next"]));
    assert_eq!(next["parallel"]["red"], serde_json::json!([]), "{next}");
    assert_eq!(
        next["parallel"]["green"],
        serde_json::json!(["R1", "R2", "R3", "R4"]),
        "{next}"
    );
    let report = e.fde(&["report"]);
    let text = format!("{}{}", stdout(&report), common::stderr(&report));
    for (id, _) in REQS {
        assert!(text.contains(id), "report must list {id}: {text}");
    }
    assert!(
        text.to_lowercase().contains("red"),
        "report must list the RED records: {text}"
    );

    let (outs, took) = round(&e, "green", &markers);
    for (i, o) in outs.iter().enumerate() {
        assert_eq!(
            code(o),
            Some(0),
            "green R{} must record: {}",
            i + 1,
            show(o)
        );
    }
    assert!(
        took < Duration::from_secs(20),
        "the 4 GREEN CMDs must run at the same time: {took:?}"
    );
    let next = json_of(&e.fde(&["run", "next"]));
    assert_eq!(next["phase"], "report", "{next}");
    let verify = e.fde(&["evidence", "verify"]);
    assert_eq!(
        code(&verify),
        Some(0),
        "verify must pass: {}",
        show(&verify)
    );
}

fn wait_with_timeout(child: &mut Child, bound: Duration) -> Option<i32> {
    let t0 = Instant::now();
    loop {
        if let Some(st) = child.try_wait().unwrap() {
            return st.code();
        }
        if t0.elapsed() > bound {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_recorder_waits_for_a_held_evidence_lock_and_then_records() {
    let e = Engagement::ratified(&REQS);
    let dir = key_dir(&e);
    fs::create_dir_all(&dir).unwrap();
    let lock_path = dir.join("evidence.lock");
    let holder = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .unwrap();
    holder.lock().expect("the test takes evidence.lock first");

    let mut child = base_command(&e, &["evidence", "red", "--req", "R1", "--cmd", "exit 1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde evidence");

    // Blocked: it must not exit within 2 s while the lock is held.
    std::thread::sleep(Duration::from_secs(2));
    assert!(
        child.try_wait().unwrap().is_none(),
        "the recorder must wait while evidence.lock is held (waiting is not a failure)"
    );

    drop(holder); // releases the flock
    let status = wait_with_timeout(&mut child, Duration::from_secs(25));
    assert_eq!(
        status,
        Some(0),
        "after the release the recorder must record and exit 0"
    );

    let ledger: Value =
        serde_json::from_str(&fs::read_to_string(dir.join("evidence.json")).unwrap()).unwrap();
    assert_eq!(
        ledger["records"].as_array().map(Vec::len),
        Some(1),
        "its record is in the ledger: {ledger}"
    );
}
