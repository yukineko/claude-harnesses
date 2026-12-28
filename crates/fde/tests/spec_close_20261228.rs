//! `fde spec close <SPEC_DIR> --req <ID> --test <CMD> --red-rev <REV>`
//! (D record fde-decide-093546898883). For a requirement implemented before
//! fde tracked it: run CMD at HEAD, require REV to be an ancestor of HEAD, and
//! record a traceability row with the distinct result `合格(履歴RED)`.
//!
//! Contract pinned: (1) CMD runs as argv (no shell) in the repo; non-zero ->
//! exit 1, nothing written. (2) REV unresolvable / not an ancestor of HEAD ->
//! exit 1, nothing written. (3) unknown req id -> exit 1, nothing written.
//! (4) success appends/updates ONE row: result `合格(履歴RED)`, the CMD, the
//! HEAD sha, the red-rev, a 64-hex requirement fingerprint (stable per
//! requirement, different between requirements); other rows are untouched.
//! (5) `fde spec pending` treats `合格(履歴RED)` as met. (6) undetermined
//! (not a git repo, garbage csv) -> exit 2, nothing written.
//!
//! WHAT THIS DOES NOT PROVE:
//! - Item (7), the fde gate refusing a model-written traceability.csv, is NOT
//!   covered: no gate code references traceability.csv and there is no seam
//!   to drive, so it is left unpinned on purpose.
//! - The fingerprint is only pinned as 64-hex / stable / per-requirement; it
//!   is NOT compared with the value `fde deliver` writes (fde has no lib
//!   target to compute it from a test).
//! - Where the red-rev lives in the row (which column) is not pinned, only
//!   that the row mentions the full red sha; the CSV quoting/BOM/CRLF of the
//!   appended row is not pinned either.
//! - The red-rev is a recorded claim: the tests never check that the test
//!   actually failed there.
//! - Concurrent closes, a spec dir outside the repo, and a CMD that cannot be
//!   spawned (other than "not a repo") are not exercised.
//!
//! Run: `cargo test -p fde --test spec_close_20261228`.
//! Written by an independent test author (CLAUDE.md section 2(a)).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

const MET: &str = "合格(履歴RED)";
const SPEC: &str = "legacy";

fn git(dir: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {o:?}");
    String::from_utf8(o.stdout).unwrap().trim().to_owned()
}

fn spec_toml() -> String {
    let mut s =
        String::from("[spec]\nid = \"legacy\"\ntitle = \"t\"\nstatus = \"draft\"\ncanon = []\n\n");
    for id in ["R1", "R2"] {
        s.push_str(&format!(
            "[[requirement]]\nid = \"{id}\"\nstatement = \"statement of {id}\"\nacceptance = [\"a {id}\"]\n\n"
        ));
    }
    s
}

struct Fx {
    _td: TempDir,
    root: PathBuf,
    first: String,
    head: String,
}

impl Fx {
    fn spec_dir(&self) -> PathBuf {
        self.root.join("docs/specs/fde").join(SPEC)
    }
    fn csv(&self) -> PathBuf {
        self.spec_dir().join("traceability.csv")
    }
    fn csv_text(&self) -> Option<String> {
        fs::read_to_string(self.csv()).ok()
    }
}

/// Two commits: `first` (spec + marker.txt) and `head` (adds second.txt).
fn fixture() -> Fx {
    let td = TempDir::new().unwrap();
    let root = td.path().to_path_buf();
    git(&root, &["init", "-q", "-b", "main"]);
    let d = root.join("docs/specs/fde").join(SPEC);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("spec.toml"), spec_toml()).unwrap();
    fs::write(root.join("marker.txt"), "m").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "one"]);
    let first = git(&root, &["rev-parse", "HEAD"]);
    fs::write(root.join("second.txt"), "s").unwrap();
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-q", "-m", "two"]);
    let head = git(&root, &["rev-parse", "HEAD"]);
    Fx {
        _td: td,
        root,
        first,
        head,
    }
}

fn close(fx: &Fx, req: &str, test: &str, rev: &str) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .current_dir(&fx.root)
        .args(["spec", "close"])
        .arg(fx.spec_dir())
        .args(["--req", req, "--test", test, "--red-rev", rev])
        .output()
        .unwrap()
}

fn pending(root: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["spec", "pending", "--root"])
        .arg(root)
        .output()
        .unwrap()
}

fn code(o: &Output) -> i32 {
    // clap also exits 2 for an unknown subcommand; that is not "undetermined".
    assert!(
        !String::from_utf8_lossy(&o.stderr).contains("unrecognized subcommand"),
        "`fde spec close` does not exist: {o:?}"
    );
    o.status.code().unwrap_or(-1)
}

fn cells(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('\u{feff}')
        .trim_matches('"')
        .split("\",\"")
        .map(str::to_owned)
        .collect()
}

/// The rows of the csv whose 要件ID is `req` and whose 結果 is `MET`, as
/// (column-name -> value) lookups plus the raw line.
fn met_rows(csv: &str, req: &str) -> Vec<(Vec<String>, Vec<String>, String)> {
    let mut lines = csv.lines();
    let header = cells(lines.next().unwrap_or(""));
    let (Some(i), Some(r)) = (
        header.iter().position(|h| h == "要件ID"),
        header.iter().position(|h| h == "結果"),
    ) else {
        return Vec::new();
    };
    lines
        .filter(|l| !l.trim().is_empty())
        .map(|l| (header.clone(), cells(l), l.to_owned()))
        .filter(|(_, c, _)| {
            c.get(i).map(String::as_str) == Some(req) && c.get(r).map(String::as_str) == Some(MET)
        })
        .collect()
}

fn col(h: &[String], c: &[String], name: &str) -> String {
    let i = h
        .iter()
        .position(|x| x == name)
        .unwrap_or_else(|| panic!("no column {name}"));
    c[i].clone()
}

fn unmet_reqs(root: &Path) -> Vec<String> {
    let o = pending(root);
    assert_eq!(code(&o), 0, "{o:?}");
    String::from_utf8(o.stdout)
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["spec"] == SPEC)
        .map(|v| v["req"].as_str().unwrap_or("").to_owned())
        .collect()
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// ---- (4) success, (5) pending ------------------------------------------

#[test]
fn success_writes_one_history_red_row_with_all_fields() {
    let fx = fixture();
    let o = close(&fx, "R1", "test -f marker.txt", &fx.first);
    assert_eq!(code(&o), 0, "{o:?}");
    let csv = fx.csv_text().expect("traceability.csv must be written");
    let rows = met_rows(&csv, "R1");
    assert_eq!(
        rows.len(),
        1,
        "exactly one 合格(履歴RED) row for R1:\n{csv}"
    );
    let (h, c, raw) = &rows[0];
    assert_eq!(col(h, c, "試験コマンド"), "test -f marker.txt");
    assert_eq!(col(h, c, "コミット"), fx.head);
    assert!(
        raw.contains(&fx.first),
        "red-rev sha missing from row: {raw}"
    );
    assert!(
        is_hex64(&col(h, c, "要件fingerprint")),
        "fingerprint: {raw}"
    );
}

#[test]
fn red_rev_may_be_given_as_a_short_name_and_is_recorded_resolved() {
    let fx = fixture();
    let o = close(&fx, "R1", "test -f marker.txt", "HEAD~1");
    assert_eq!(code(&o), 0, "{o:?}");
    let csv = fx.csv_text().expect("written");
    assert!(
        csv.contains(&fx.first),
        "HEAD~1 must be recorded as the resolved sha:\n{csv}"
    );
}

#[test]
fn closing_twice_updates_instead_of_duplicating_and_fingerprint_is_stable() {
    let fx = fixture();
    assert_eq!(code(&close(&fx, "R1", "test -f marker.txt", &fx.first)), 0);
    let before = met_rows(&fx.csv_text().unwrap(), "R1");
    let o = close(&fx, "R1", "test -f second.txt", &fx.first);
    assert_eq!(code(&o), 0, "{o:?}");
    let after = met_rows(&fx.csv_text().unwrap(), "R1");
    assert_eq!(
        after.len(),
        1,
        "a re-close must update the row, not add one"
    );
    let (h, c, _) = &after[0];
    assert_eq!(col(h, c, "試験コマンド"), "test -f second.txt");
    let (h0, c0, _) = &before[0];
    assert_eq!(col(h, c, "要件fingerprint"), col(h0, c0, "要件fingerprint"));
}

#[test]
fn fingerprints_differ_between_requirements_and_other_rows_are_untouched() {
    let fx = fixture();
    assert_eq!(code(&close(&fx, "R1", "test -f marker.txt", &fx.first)), 0);
    let r1_line = met_rows(&fx.csv_text().unwrap(), "R1")[0].2.clone();
    assert_eq!(code(&close(&fx, "R2", "test -f marker.txt", &fx.first)), 0);
    let csv = fx.csv_text().unwrap();
    assert!(
        csv.lines().any(|l| l == r1_line),
        "R1's row changed when R2 was closed:\n{csv}"
    );
    let r1 = &met_rows(&csv, "R1")[0];
    let r2 = &met_rows(&csv, "R2")[0];
    assert_ne!(
        col(&r1.0, &r1.1, "要件fingerprint"),
        col(&r2.0, &r2.1, "要件fingerprint")
    );
}

#[test]
fn pending_no_longer_lists_a_closed_requirement_but_keeps_the_other() {
    let fx = fixture();
    let mut before = unmet_reqs(&fx.root);
    before.sort();
    assert_eq!(
        before,
        ["R1", "R2"],
        "precondition: both unmet before close"
    );
    assert_eq!(code(&close(&fx, "R1", "test -f marker.txt", &fx.first)), 0);
    assert_eq!(unmet_reqs(&fx.root), ["R2"]);
}

#[test]
fn pending_counts_a_hand_written_history_red_row_as_met() {
    let fx = fixture();
    let header = [
        "要件ID",
        "試験コマンド",
        "結果",
        "終了コード",
        "コミット",
        "証跡ID",
        "要件fingerprint",
        "kind",
    ];
    let q = |c: &[&str]| {
        format!(
            "{}\r\n",
            c.iter()
                .map(|x| format!("\"{x}\""))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let fp = "a".repeat(64);
    let csv = format!(
        "\u{feff}{}{}",
        q(&header),
        q(&["R1", "cmd", MET, "0", &fx.head, "", &fp, ""])
    );
    fs::write(fx.csv(), csv).unwrap();
    assert_eq!(unmet_reqs(&fx.root), ["R2"]);
}

// ---- (1) CMD semantics --------------------------------------------------

#[test]
fn failing_test_refuses_with_exit_1_and_writes_nothing() {
    let fx = fixture();
    let o = close(&fx, "R1", "test -f no-such-file.txt", &fx.first);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(fx.csv_text().is_none(), "nothing may be written");
}

#[test]
fn cmd_is_argv_not_a_shell() {
    let fx = fixture();
    // With a shell this would create shellproof.txt; as argv `echo` just
    // prints its arguments, including the `>`.
    let o = close(&fx, "R1", "echo hi > shellproof.txt", &fx.first);
    assert!(
        !fx.root.join("shellproof.txt").exists(),
        "CMD was run through a shell"
    );
    assert_eq!(code(&o), 0, "{o:?}");
}

#[test]
fn cmd_runs_with_the_repo_as_cwd() {
    let fx = fixture();
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .current_dir(std::env::temp_dir())
        .args(["spec", "close"])
        .arg(fx.spec_dir())
        .args([
            "--req",
            "R1",
            "--test",
            "test -f marker.txt",
            "--red-rev",
            &fx.first,
        ])
        .output()
        .unwrap();
    assert_eq!(
        code(&o),
        0,
        "marker.txt is only visible with the repo as cwd: {o:?}"
    );
}

// ---- (2) red-rev --------------------------------------------------------

#[test]
fn unresolvable_red_rev_refuses_with_exit_1_and_writes_nothing() {
    let fx = fixture();
    let o = close(&fx, "R1", "test -f marker.txt", "no-such-rev-zzz");
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(fx.csv_text().is_none());
}

#[test]
fn red_rev_not_an_ancestor_of_head_refuses_with_exit_1() {
    let fx = fixture();
    git(&fx.root, &["checkout", "-q", "-b", "side", "HEAD~1"]);
    fs::write(fx.root.join("side.txt"), "x").unwrap();
    git(&fx.root, &["add", "-A"]);
    git(&fx.root, &["commit", "-q", "-m", "side"]);
    let side = git(&fx.root, &["rev-parse", "HEAD"]);
    git(&fx.root, &["checkout", "-q", "main"]);
    let o = close(&fx, "R1", "test -f marker.txt", &side);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(fx.csv_text().is_none());
}

// ---- (3) req id ---------------------------------------------------------

#[test]
fn unknown_requirement_refuses_with_exit_1_and_writes_nothing() {
    let fx = fixture();
    let o = close(&fx, "R9", "test -f marker.txt", &fx.first);
    assert_eq!(code(&o), 1, "{o:?}");
    assert!(fx.csv_text().is_none());
}

// ---- (6) undetermined ---------------------------------------------------

#[test]
fn garbage_csv_is_undetermined_exit_2_and_left_untouched() {
    let fx = fixture();
    let garbage = "\"unterminated,\"\"x";
    fs::write(fx.csv(), garbage).unwrap();
    let o = close(&fx, "R1", "test -f marker.txt", &fx.first);
    assert_eq!(code(&o), 2, "{o:?}");
    assert_eq!(fx.csv_text().as_deref(), Some(garbage));
}

#[test]
fn not_a_git_repository_is_undetermined_exit_2_and_writes_nothing() {
    let td = TempDir::new().unwrap();
    let d = td.path().join("docs/specs/fde").join(SPEC);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("spec.toml"), spec_toml()).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .current_dir(td.path())
        .env(
            "GIT_CEILING_DIRECTORIES",
            td.path().parent().unwrap_or(td.path()),
        )
        .args(["spec", "close"])
        .arg(&d)
        .args(["--req", "R1", "--test", "true", "--red-rev", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(code(&o), 2, "{o:?}");
    assert!(!d.join("traceability.csv").exists());
}
