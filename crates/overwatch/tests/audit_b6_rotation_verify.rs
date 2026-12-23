//! want c7db6dae (review R49-2/R49-3): `overwatch audit verify|export --dir`
//! over a ROTATED audit log, and verify surfacing recorded append failures.
//! See crates/harness-core/tests/audit_b6_rotation.rs for the writer-side pins.
//!
//! PINNED CLI (reversible; test author's choices):
//! - `--dir D` verifies `D/audit.1.jsonl, audit.2.jsonl, ... (numeric order),
//!   then D/audit.jsonl` as ONE chain. intact => exit 0, stdout `intact`,
//!   total entry count across segments, head = last line's `hash`.
//! - Tampering in a rotated segment => exit 1, `first bad seq: <n>`.
//! - A missing MIDDLE segment => exit 1 (not 2): the gap is detected, the
//!   chain is demonstrably broken; the first line after the gap is the first
//!   bad seq (its `prev` does not follow). (It is not "cannot tell".)
//! - Failures: when `D/audit-failures` (JSON Lines, one per dropped append)
//!   has N > 0 lines, stdout contains `append failures: N`, and a chain that
//!   would be intact exits 3 (new, distinct: "intact but incomplete" is not
//!   clean, CLAUDE.md section 1). A broken chain stays exit 1 and still
//!   prints the count. Absent/empty failures file => no effect (exit 0).
//!   An unreadable failures file (e.g. a directory) => exit 2 undetermined.
//! - `export --dir` writes all segments' bytes concatenated in order.
//!
//! RED on main: no rotation exists, verify reads only `audit.jsonl`, and
//! never mentions failures.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Mutex;

use chrono::Utc;
use harness_core::audit::{append_in, audit_path, Record};
use harness_core::scope::{resolve_with, Scope, UserId};
use harness_core::verdict::Determination;

static ENV: Mutex<()> = Mutex::new(());

/// Build `n` entries with a 1-byte limit => one line per segment:
/// audit.1..(n-1).jsonl hold seq 0..n-2, audit.jsonl holds seq n-1.
fn make_rotated(n: usize) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path().join("r1");
    std::fs::create_dir_all(&r).unwrap();
    for args in [vec!["init", "-q"], vec!["commit", "-q", "--allow-empty", "-m", "i"]] {
        let mut c = Command::new("git");
        harness_core::git_env::scrub(&mut c);
        let o = c
            .arg("-C")
            .arg(&r)
            .args(["-c", "user.email=t@example.invalid", "-c", "user.name=t"])
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success());
    }
    let sc: Scope = match resolve_with(|| Determination::Known(UserId::new("1000")), &r) {
        Determination::Known(s) => s,
        Determination::Undetermined(w) => panic!("{w:?}"),
    };
    let root = tmp.path().join("audit");
    {
        let _g = ENV.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("HARNESS_AUDIT_MAX_BYTES", "1");
        for i in 0..n {
            let tool = format!("Tool{i}");
            append_in(
                &root,
                &sc,
                &Record { tool: &tool, gate: "blastguard", outcome: "allow", rule: None, session: "s" },
                Utc::now(),
            )
            .unwrap();
        }
        std::env::remove_var("HARNESS_AUDIT_MAX_BYTES");
    }
    let dir = audit_path(&root, &sc).parent().unwrap().to_path_buf();
    (tmp, dir)
}

fn ow(args: &[&str], home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_overwatch"))
        .args(args)
        .env("HOME", home)
        .env_remove("HARNESS_AUDIT_DIR")
        .env_remove("HARNESS_AUDIT_MAX_BYTES")
        .output()
        .unwrap()
}

fn verify_dir(d: &Path, home: &Path) -> Output {
    ow(&["audit", "verify", "--dir", d.to_str().unwrap()], home)
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

fn code(o: &Output) -> i32 {
    o.status.code().expect("exited normally")
}

#[test]
fn rotated_chain_verifies_intact_across_segments_with_total_count_and_head() {
    let (tmp, dir) = make_rotated(4);
    assert!(dir.join("audit.1.jsonl").exists(), "fixture must be rotated");
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 0, "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("intact"), "{t}");
    assert!(t.contains('4'), "total entry count across segments (4): {t}");
    let live = std::fs::read_to_string(dir.join("audit.jsonl")).unwrap();
    let head = serde_json::from_str::<serde_json::Value>(live.lines().last().unwrap()).unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(t.contains(&head), "head hash of the live file: {t}");
}

#[test]
fn tampering_in_a_rotated_segment_is_exit_1_naming_the_first_bad_seq() {
    let (tmp, dir) = make_rotated(4);
    let seg = dir.join("audit.2.jsonl"); // holds seq 1
    let s = std::fs::read_to_string(&seg).unwrap().replace("Tool1", "Evil");
    std::fs::write(&seg, s).unwrap();
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("first bad seq: 1"), "{}", text(&o));
}

#[test]
fn missing_middle_segment_is_exit_1_with_first_bad_seq_after_the_gap() {
    let (tmp, dir) = make_rotated(4);
    std::fs::remove_file(dir.join("audit.2.jsonl")).unwrap(); // seq 1 gone
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 1, "a gap in the chain is broken, not intact: {}", text(&o));
    assert!(text(&o).contains("first bad seq: 2"), "{}", text(&o));
}

#[test]
fn recorded_append_failures_are_printed_and_make_an_intact_chain_exit_3() {
    let (tmp, dir) = make_rotated(3);
    std::fs::write(
        dir.join("audit-failures"),
        "{\"ts\":\"2026-12-24T00:00:00.000Z\",\"gate\":\"blastguard\",\"error\":\"x\"}\n{\"ts\":\"2026-12-24T00:00:01.000Z\",\"gate\":\"blastguard\",\"error\":\"y\"}\n",
    )
    .unwrap();
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 3, "intact-but-incomplete must not be exit 0: {}", text(&o));
    assert!(text(&o).contains("append failures: 2"), "{}", text(&o));
}

#[test]
fn a_broken_chain_with_failures_stays_exit_1_and_still_prints_the_count() {
    let (tmp, dir) = make_rotated(3);
    std::fs::write(dir.join("audit-failures"), "{\"gate\":\"g\",\"error\":\"x\"}\n").unwrap();
    let seg = dir.join("audit.1.jsonl");
    let s = std::fs::read_to_string(&seg).unwrap().replace("Tool0", "Evil");
    std::fs::write(&seg, s).unwrap();
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("append failures: 1"), "{}", text(&o));
}

#[test]
fn absent_or_empty_failures_file_does_not_affect_an_intact_chain() {
    let (tmp, dir) = make_rotated(3);
    assert_eq!(code(&verify_dir(&dir, tmp.path())), 0);
    std::fs::write(dir.join("audit-failures"), "").unwrap();
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 0, "{}", text(&o));
}

#[test]
fn unreadable_failures_file_is_undetermined_exit_2_not_clean() {
    let (tmp, dir) = make_rotated(3);
    std::fs::create_dir(dir.join("audit-failures")).unwrap();
    let o = verify_dir(&dir, tmp.path());
    assert_eq!(code(&o), 2, "cannot read the failure record => cannot tell: {}", text(&o));
}

#[test]
fn export_dir_concatenates_all_segments_in_order_and_the_copy_verifies() {
    let (tmp, dir) = make_rotated(4);
    let out = tmp.path().join("export.jsonl");
    let o = ow(
        &["audit", "export", "--dir", dir.to_str().unwrap(), "--out", out.to_str().unwrap()],
        tmp.path(),
    );
    assert_eq!(code(&o), 0, "{}", text(&o));
    let mut want = Vec::new();
    for n in 1..=3 {
        want.extend(std::fs::read(dir.join(format!("audit.{n}.jsonl"))).unwrap());
    }
    want.extend(std::fs::read(dir.join("audit.jsonl")).unwrap());
    assert_eq!(std::fs::read(&out).unwrap(), want, "all segments, in chain order");
    let v = ow(&["audit", "verify", "--file", out.to_str().unwrap()], tmp.path());
    assert_eq!(code(&v), 0, "the single-file export is a self-contained chain: {}", text(&v));
}
