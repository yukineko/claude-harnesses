#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro: crates/fde/src/main.rs has `print!("quit=1\n");`, which trips
//! `clippy::print_with_newline` (`cargo clippy -p fde --bin fde -- -D clippy::print_with_newline`).
//! The clippy run itself is the authority; this test runs it and fails while it fails.

use std::process::Command;

#[test]
#[ignore = "slow: runs cargo clippy (~14 s); fixed in bebbdd9f, run with --include-ignored"]
fn fde_bin_has_no_print_with_newline() {
    let out = Command::new(env!("CARGO"))
        .args([
            "clippy",
            "-p",
            "fde",
            "--bin",
            "fde",
            "--",
            "-D",
            "clippy::print_with_newline",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "clippy::print_with_newline fires:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
