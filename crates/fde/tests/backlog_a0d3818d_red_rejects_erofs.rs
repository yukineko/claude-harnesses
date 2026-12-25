// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog a0d3818d: a CMD that failed because it tried to write to a
//! read-only file system must not be recorded as RED.
//!
//! Written by an independent test author; the implementer must not edit these
//! tests (removing the `#[ignore]` attributes together with the fix excepted).
//!
//! Contract under test (spec fde-a0d3818d R1): when `fde evidence red` CMD
//! exits non-zero and its output contains `read-only file system` (any case),
//! `EROFS` or `os error 30`, nothing is recorded and fde exits 2. GREEN is
//! unaffected.
//!
//! The CMDs build the marker words with `printf` so that the words appear
//! only in CMD's OUTPUT, never in the CMD text itself.
//!
//! Not proven here: an EROFS failure whose output is swallowed, other
//! environment failures (network, permission, disk full), the macOS
//! `sandbox-exec` behaviour, and the wording of fde's refusal message.

mod common;

use std::fs;
use std::process::{Command, Output};

use common::{code, show, snapshot_files, stderr, stdout, Engagement};

fn assert_code(out: &Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

fn ev(e: &Engagement, kind: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", "R1", "--cmd", cmd])
}

/// Fixture check: run outside fde, `cmd` exits non-zero and prints `marker`.
/// Then `fde evidence red` must exit 2 and leave the state dir as is.
fn assert_red_refused(cmd: &str, marker: &str, what: &str) {
    let e = Engagement::ratified(&[("R1", "first")]);
    let raw = Command::new("sh")
        .args(["-c", cmd])
        .current_dir(e.root())
        .output()
        .expect("spawn sh");
    assert_eq!(code(&raw), Some(1), "fixture: {}", show(&raw));
    let printed = format!("{}{}", stdout(&raw), stderr(&raw));
    assert!(printed.contains(marker), "fixture: {}", show(&raw));

    let before = snapshot_files(&e.state.path);
    let out = ev(&e, "red", cmd);
    let changed = before != snapshot_files(&e.state.path);
    assert_eq!(
        code(&out),
        Some(2),
        "{what}: state dir changed={changed}: {}",
        show(&out)
    );
    assert!(!changed, "{what}: nothing may be recorded: {}", show(&out));
    assert_code(&e.fde(&["evidence", "verify"]), 1, "R1 still unmeasured");
}

#[test]
#[ignore = "backlog a0d3818d: evidence red records EROFS failures as RED"]
fn red_with_read_only_file_system_on_stderr_is_refused() {
    assert_red_refused(
        "printf 'touch: x: Read-only %s system\\n' file >&2; exit 1",
        "Read-only file system",
        "RED with `Read-only file system` output",
    );
}

#[test]
#[ignore = "backlog a0d3818d: evidence red records EROFS failures as RED"]
fn red_with_os_error_30_on_stdout_is_refused() {
    assert_red_refused(
        "printf 'Os { code: 30 } (os %s 30)\\n' error; exit 1",
        "os error 30",
        "RED with `os error 30` output only",
    );
}

#[test]
#[ignore = "backlog a0d3818d: evidence red records EROFS failures as RED"]
fn red_with_node_style_lowercase_erofs_is_refused() {
    assert_red_refused(
        "printf \"Error: E%s: read-only %s system, open '/var/tmp/x'\\n\" ROFS file >&2; exit 1",
        "Error: EROFS: read-only file system, open '/var/tmp/x'",
        "RED with Node-style EROFS output",
    );
}

#[test]
#[ignore = "backlog a0d3818d: evidence red records EROFS failures as RED"]
fn red_with_go_style_lowercase_message_is_refused() {
    assert_red_refused(
        "printf 'open /var/tmp/x: read-only %s system\\n' file >&2; exit 1",
        "open /var/tmp/x: read-only file system",
        "RED with Go-style lowercase output",
    );
}

// ------------------------------------------------------------- controls

#[test]
fn red_without_the_markers_is_still_recorded_control() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let cmd = "test -f done.txt || { echo 'assertion failed' >&2; exit 1; }";
    assert_code(&ev(&e, "red", cmd), 0, "RED with an ordinary failure");
    assert_code(&e.fde(&["evidence", "verify"]), 1, "RED only is incomplete");
    // GREEN is accepted only on top of a recorded RED of the same CMD.
    fs::write(e.root().join("done.txt"), "").unwrap();
    assert_code(&ev(&e, "green", cmd), 0, "GREEN after the RED");
    assert_code(&e.fde(&["evidence", "verify"]), 0, "complete");
}

#[test]
fn green_printing_the_markers_is_still_recorded_control() {
    let e = Engagement::ratified(&[("R1", "first")]);
    // Fails silently before the flag exists; prints both markers and exits 0 after.
    let cmd = "test -f done.txt || exit 1; \
               printf 'Read-only %s system\\n' file; \
               printf 'os %s 30\\n' error >&2";
    assert_code(&ev(&e, "red", cmd), 0, "RED without any marker output");
    fs::write(e.root().join("done.txt"), "").unwrap();
    // Fixture check: with the flag present the CMD really prints both markers.
    let raw = Command::new("sh")
        .args(["-c", cmd])
        .current_dir(e.root())
        .output()
        .expect("spawn sh");
    assert_eq!(code(&raw), Some(0), "fixture: {}", show(&raw));
    assert!(
        stdout(&raw).contains("Read-only file system"),
        "{}",
        show(&raw)
    );
    assert!(stderr(&raw).contains("os error 30"), "{}", show(&raw));
    let out = ev(&e, "green", cmd);
    assert_code(&out, 0, "GREEN whose output carries the markers");
    assert_code(&e.fde(&["evidence", "verify"]), 0, "complete");
}
