#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Fixed (askroute 0.1.11); kept as regression guards, not ignored.
//! Originally RED (2026-12-13, p2 finding 4): `cargo clippy -p askroute --all-targets` fails
//! with `clippy::option_env_unwrap` at
//! tests/backlog_20261212_f8_prose_question_not_asked.rs:27 and
//! tests/fde_askroute_r1_stop_contract.rs:28, both of which write
//! `option_env!("CARGO_BIN_EXE_askroute")` (Cargo always sets that variable for
//! integration tests of a crate with a `[[bin]]`, so the `option_env!` + later
//! unwrap is the lint's target).
//!
//! The deterministic stand-in for running clippy here (a nested clippy build
//! inside `cargo test` would deadlock on the build lock) is a scan of this
//! crate's test sources for the exact construct the lint rejects. It is a
//! PROXY for the clippy run, not the clippy run itself: the authoritative
//! check is `cargo clippy -p askroute --all-targets` exiting 0.

use std::path::Path;

#[test]
fn no_option_env_cargo_bin_exe_in_tests() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        for (i, line) in src.lines().enumerate() {
            let t = line.trim_start();
            if t.starts_with("//") {
                continue;
            }
            if line.contains("option_env!(\"CARGO_BIN_EXE_") {
                offenders.push(format!("{}:{}", path.display(), i + 1));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "option_env!(CARGO_BIN_EXE_*) trips clippy::option_env_unwrap: {offenders:?}"
    );
}
