// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t9 R2 (hypothesis side): `hypothesis await-measurement ID --run X` on an
//! already decided (validated / rejected) hypothesis must be refused with exit 2
//! and leave the hypothesis decided. The decided state is produced with the real
//! binary (`add` then `validate` / `reject`), not by writing the store.
//!
//! exit 2 must be a real refusal: stderr showing a clap usage error fails the test.
//!
//! NOT proven here: the `fde intake done` side of R2 (fake hypothesis / backlog).

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn temp_home(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hypothesis-t9r2-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn hyp(home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_hypothesis"))
        .args(args)
        .env("HOME", home)
        .output()
        .expect("binary runs")
}

fn out(o: &Output) -> String {
    format!(
        "exit={:?} stdout={:?} stderr={:?}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn store_bytes(home: &Path) -> Vec<u8> {
    std::fs::read(home.join(".hypothesis").join("hypotheses.toml")).unwrap()
}

fn status_of(home: &Path, id: &str) -> String {
    let o = hyp(home, &["list", "--json"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    let v: Vec<serde_json::Value> = serde_json::from_slice(&o.stdout).unwrap();
    v.iter()
        .find(|h| h["id"] == id)
        .map(|h| h["status"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| panic!("{id} not listed: {v:?}"))
}

fn add(home: &Path) -> String {
    let o = hyp(home, &["add", "a bet"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

fn assert_refused(home: &Path, id: &str, decided: &str) {
    assert_eq!(status_of(home, id), decided, "precondition");
    let before = store_bytes(home);
    let o = hyp(home, &["await-measurement", id, "--run", "fde-test-run"]);
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(
        !e.contains("unrecognized subcommand") && !e.contains("Usage:"),
        "must be a real refusal, not a usage error: {}",
        out(&o)
    );
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(
        !e.trim().is_empty(),
        "the refusal states its reason: {}",
        out(&o)
    );
    assert_eq!(status_of(home, id), decided, "status must stay {decided}");
    assert_eq!(store_bytes(home), before, "the store must not change");
}

#[test]
fn await_measurement_on_validated_is_refused() {
    let home = temp_home("validated");
    let id = add(&home);
    let o = hyp(&home, &["validate", &id, "--evidence", "observed"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_refused(&home, &id, "validated");
}

#[test]
fn await_measurement_on_rejected_is_refused() {
    let home = temp_home("rejected");
    let id = add(&home);
    let o = hyp(&home, &["reject", &id, "--reason", "disproved"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert_refused(&home, &id, "rejected");
}
