//! want a14a2095 / DESIGN-client-delivery B6: `overwatch audit verify|export`
//! over the per-scope hash-chained audit log written by `harness_core::audit`.
//!
//! PINNED CLI (reversible; master design):
//! - home = overwatch: it already reads gate logs / review-queue and is the
//!   "integrated review window"; a customer export is a review artefact.
//! - `overwatch audit verify (--dir D | --file F)`: D is the scoped dir holding
//!   `audit.jsonl`; F names the file directly. Exit 0 intact (stdout has
//!   `intact`, the entry count and the head hash = last line's `hash`);
//!   exit 1 broken chain (stdout+stderr contain `first bad seq: <n>`);
//!   exit 2 undetermined: absent file (message contains `no audit log`),
//!   unreadable, non-UTF8, or unparseable JSON on a NON-final line.
//!   A cut-off final line (partial JSON, no trailing newline) is a
//!   truncation = exit 1 naming its seq. Silence or exit 0 is never the
//!   answer for "cannot tell".
//! - `overwatch audit export --dir D --out FILE`: verifies first; on an intact
//!   chain writes FILE as JSON Lines byte-identical to the source (so the
//!   export verifies with `--file`) and exits 0; broken chain -> exit 1,
//!   undetermined -> exit 2, and in both cases FILE is NOT created.
//! - Known limit (not tested, backlog): deleting whole trailing lines is not
//!   detectable by the chain alone; an external anchor of the head hash is needed.
//!
//! RED on main: `harness_core::audit` and the `audit` subcommand do not exist.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chrono::Utc;
use harness_core::audit::{append_in, audit_path, Record};
use harness_core::scope::{resolve_with, Scope, UserId};
use harness_core::verdict::Determination;

fn make_chain(n: usize) -> (tempfile::TempDir, PathBuf) {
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
    for i in 0..n {
        let tool = format!("Tool{i}");
        let outcome = if i % 2 == 0 { "allow" } else { "deny" };
        append_in(
            &root,
            &sc,
            &Record { tool: &tool, gate: "blastguard", outcome, rule: None, session: "s" },
            Utc::now(),
        )
        .unwrap();
    }
    let f = audit_path(&root, &sc);
    (tmp, f)
}

fn ow(args: &[&str], home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_overwatch"))
        .args(args)
        .env("HOME", home)
        .env_remove("HARNESS_AUDIT_DIR")
        .output()
        .unwrap()
}

fn verify_file(f: &Path, home: &Path) -> Output {
    ow(&["audit", "verify", "--file", f.to_str().unwrap()], home)
}

fn text(o: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}

fn read_lines(f: &Path) -> Vec<String> {
    std::fs::read_to_string(f).unwrap().lines().map(str::to_string).collect()
}

fn write_lines(f: &Path, ls: &[String]) {
    let mut s = ls.join("\n");
    s.push('\n');
    std::fs::write(f, s).unwrap();
}

#[test]
fn intact_chain_verifies_exit_0_and_reports_count_and_head() {
    let (tmp, f) = make_chain(4);
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 0, "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("intact"), "{t}");
    assert!(t.contains('4'), "entry count: {t}");
    let last: serde_json::Value = serde_json::from_str(read_lines(&f).last().unwrap()).unwrap();
    assert!(t.contains(last["hash"].as_str().unwrap()), "head hash: {t}");
}

#[test]
fn verify_by_dir_finds_audit_jsonl_in_the_scoped_dir() {
    let (tmp, f) = make_chain(2);
    let o = ow(&["audit", "verify", "--dir", f.parent().unwrap().to_str().unwrap()], tmp.path());
    assert_eq!(code(&o), 0, "{}", text(&o));
}

#[test]
fn editing_a_middle_line_is_exit_1_naming_the_first_bad_seq() {
    let (tmp, f) = make_chain(5);
    let mut ls = read_lines(&f);
    ls[2] = ls[2].replace("Tool2", "ToolX");
    write_lines(&f, &ls);
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("first bad seq: 2"), "{}", text(&o));
}

#[test]
fn deleting_a_middle_line_is_exit_1_naming_the_first_bad_seq() {
    let (tmp, f) = make_chain(5);
    let mut ls = read_lines(&f);
    ls.remove(2); // line seq 3 now sits at position 2
    write_lines(&f, &ls);
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("first bad seq: 2"), "expected position 2: {}", text(&o));
}

#[test]
fn reordering_two_lines_is_exit_1() {
    let (tmp, f) = make_chain(5);
    let mut ls = read_lines(&f);
    ls.swap(1, 2);
    write_lines(&f, &ls);
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("first bad seq: 1"), "{}", text(&o));
}

#[test]
fn truncating_the_last_line_midway_is_exit_1_not_intact() {
    let (tmp, f) = make_chain(3);
    let s = std::fs::read_to_string(&f).unwrap();
    let cut = &s[..s.len() - 20]; // drops the tail and the trailing newline
    std::fs::write(&f, cut).unwrap();
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(text(&o).contains("first bad seq: 2"), "{}", text(&o));
}

#[test]
fn corrupt_json_in_a_middle_line_is_exit_2_undetermined_not_0() {
    let (tmp, f) = make_chain(4);
    let mut ls = read_lines(&f);
    ls[1] = "{not json".to_string();
    write_lines(&f, &ls);
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 2, "{}", text(&o));
}

#[test]
fn non_utf8_bytes_are_exit_2() {
    let (tmp, f) = make_chain(2);
    std::fs::write(&f, [0xff, 0xfe, b'\n']).unwrap();
    let o = verify_file(&f, tmp.path());
    assert_eq!(code(&o), 2, "{}", text(&o));
}

#[test]
fn path_that_is_a_directory_is_unreadable_exit_2() {
    let (tmp, f) = make_chain(1);
    let d = f.parent().unwrap().join("sub.jsonl");
    std::fs::create_dir_all(&d).unwrap();
    let o = verify_file(&d, tmp.path());
    assert_eq!(code(&o), 2, "{}", text(&o));
}

#[test]
fn absent_log_is_explicit_no_audit_log_non_zero_never_intact() {
    let tmp = tempfile::tempdir().unwrap();
    let o = ow(&["audit", "verify", "--dir", tmp.path().to_str().unwrap()], tmp.path());
    assert_eq!(code(&o), 2, "{}", text(&o));
    let t = text(&o);
    assert!(t.contains("no audit log"), "{t}");
    assert!(!t.contains("intact"), "{t}");
}

#[test]
fn empty_log_file_is_not_intact_exit_2() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("audit.jsonl"), "").unwrap();
    let o = ow(&["audit", "verify", "--dir", tmp.path().to_str().unwrap()], tmp.path());
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(text(&o).contains("no audit log"), "{}", text(&o));
}

#[test]
fn export_of_intact_chain_round_trips_and_exported_file_verifies() {
    let (tmp, f) = make_chain(4);
    let out = tmp.path().join("export.jsonl");
    let o = ow(
        &["audit", "export", "--dir", f.parent().unwrap().to_str().unwrap(), "--out", out.to_str().unwrap()],
        tmp.path(),
    );
    assert_eq!(code(&o), 0, "{}", text(&o));
    assert_eq!(std::fs::read(&out).unwrap(), std::fs::read(&f).unwrap(), "verbatim JSON Lines");
    let v = verify_file(&out, tmp.path());
    assert_eq!(code(&v), 0, "{}", text(&v));
}

#[test]
fn export_of_broken_chain_exits_1_and_writes_nothing() {
    let (tmp, f) = make_chain(4);
    let mut ls = read_lines(&f);
    ls[1] = ls[1].replace("Tool1", "Evil");
    write_lines(&f, &ls);
    let out = tmp.path().join("export.jsonl");
    let o = ow(
        &["audit", "export", "--dir", f.parent().unwrap().to_str().unwrap(), "--out", out.to_str().unwrap()],
        tmp.path(),
    );
    assert_eq!(code(&o), 1, "{}", text(&o));
    assert!(!out.exists(), "a broken chain must not be exported");
}

#[test]
fn export_of_undetermined_log_exits_2_and_writes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("export.jsonl");
    let o = ow(
        &["audit", "export", "--dir", tmp.path().to_str().unwrap(), "--out", out.to_str().unwrap()],
        tmp.path(),
    );
    assert_eq!(code(&o), 2, "{}", text(&o));
    assert!(!out.exists());
}
