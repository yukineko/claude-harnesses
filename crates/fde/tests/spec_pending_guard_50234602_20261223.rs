// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 50234602: `fde spec pending` — how a PASS row (`合格(失敗確認なし)`)
//! counts (it completes a regression guard, column `kind` = `guard`, only; the
//! ruling of 2026-12-14), and the inputs that cannot be judged (exit 2 with
//! nothing on stdout).
//!
//! Run: `cargo test -p fde --test spec_pending_guard_50234602_20261223`.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

/// The header and the cell quoting of `fde deliver`: BOM, every cell quoted,
/// CRLF, `kind` last.
const HEADER: [&str; 7] = [
    "要件ID",
    "試験コマンド",
    "結果",
    "終了コード",
    "コミット",
    "証跡ID",
    "kind",
];

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

const PASS: &str = "合格(失敗確認なし)";

fn line(cells: &[&str]) -> String {
    let quoted: Vec<String> = cells
        .iter()
        .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
        .collect();
    format!("{}\r\n", quoted.join(","))
}

fn pass_row(id: &str, kind: &str) -> String {
    line(&[id, "cargo test", PASS, "0", COMMIT, "ev-1", kind])
}

fn trace(rows: &[String]) -> String {
    format!("\u{feff}{}{}", line(&HEADER), rows.concat())
}

/// The table without the `kind` column.
fn trace_without_kind(ids_results: &[(&str, &str)]) -> String {
    let mut s = format!("\u{feff}{}", line(&HEADER[..6]));
    for (id, result) in ids_results {
        s.push_str(&line(&[id, "cargo test", result, "0", COMMIT, "ev-1"]));
    }
    s
}

fn spec_toml(ids: &[&str]) -> String {
    let mut s = String::new();
    for id in ids {
        s.push_str(&format!(
            "[[requirement]]\nid = \"{id}\"\nstatement = \"statement of {id}\"\nacceptance = [\"a\"]\n\n"
        ));
    }
    s
}

fn put_spec(root: &Path, name: &str, spec: &str, csv: Option<&str>) {
    let d = root.join("docs/specs/fde").join(name);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("spec.toml"), spec).unwrap();
    if let Some(csv) = csv {
        fs::write(d.join("traceability.csv"), csv).unwrap();
    }
}

fn pending(root: &Path) -> Output {
    let home = TempDir::new().unwrap();
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["spec", "pending", "--root", root.to_str().unwrap()])
        .current_dir(home.path())
        .env("HOME", home.path())
        .env("FDE_STATE_DIR", home.path().join("state"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
}

/// Exit 0, and the stdout lines as JSON, sorted (line order is not specified).
#[track_caller]
fn listed(o: &Output) -> Vec<Value> {
    let out = String::from_utf8(o.stdout.clone()).unwrap();
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(0), "stdout={out:?} stderr={err:?}");
    let mut v: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l:?}: {e}")))
        .collect();
    v.sort_by_key(|x| x.to_string());
    v
}

fn no_green(spec: &str, req: &str) -> Value {
    json!({"spec": spec, "req": req, "reason": "no_green"})
}

/// Exit 2, nothing on stdout, and stderr names the spec directory that could not
/// be judged. (A usage error also exits 2, so the name tells the two apart.)
#[track_caller]
fn assert_undetermined(o: &Output, spec: &str) {
    let out = String::from_utf8_lossy(&o.stdout);
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "stdout={out:?} stderr={err:?}");
    assert!(out.is_empty(), "stdout is not empty: {out:?}");
    assert!(err.contains(spec), "stderr does not name {spec}: {err:?}");
}

#[test]
fn a_pass_row_completes_a_guard_requirement() {
    let t = TempDir::new().unwrap();
    // R2 has no row: it shows that the spec was really judged.
    put_spec(
        t.path(),
        "sp-guard",
        &spec_toml(&["R1", "R2"]),
        Some(&trace(&[pass_row("R1", "guard")])),
    );
    assert_eq!(listed(&pending(t.path())), [no_green("sp-guard", "R2")]);
}

#[test]
fn a_pass_row_does_not_complete_a_requirement_that_is_not_a_guard() {
    let t = TempDir::new().unwrap();
    put_spec(
        t.path(),
        "sp-plain",
        &spec_toml(&["R1"]),
        Some(&trace(&[pass_row("R1", "")])),
    );
    assert_eq!(listed(&pending(t.path())), [no_green("sp-plain", "R1")]);
}

#[test]
fn without_a_kind_column_no_requirement_is_a_guard() {
    let t = TempDir::new().unwrap();
    // R2 is GREEN: it shows that the table without `kind` was really read.
    put_spec(
        t.path(),
        "sp-nokind",
        &spec_toml(&["R1", "R2"]),
        Some(&trace_without_kind(&[("R1", PASS), ("R2", "合格")])),
    );
    assert_eq!(listed(&pending(t.path())), [no_green("sp-nokind", "R1")]);
}

#[test]
fn a_spec_without_requirements_is_undetermined() {
    for spec in ["", "requirement = []\n"] {
        let t = TempDir::new().unwrap();
        put_spec(t.path(), "sp-empty", spec, Some(&trace(&[])));
        assert_undetermined(&pending(t.path()), "sp-empty");
    }
}

#[test]
fn a_repeated_requirement_id_is_undetermined() {
    let t = TempDir::new().unwrap();
    put_spec(t.path(), "sp-dup", &spec_toml(&["R1", "R1"]), None);
    assert_undetermined(&pending(t.path()), "sp-dup");
}

#[test]
fn a_spec_directory_without_spec_toml_is_undetermined() {
    let t = TempDir::new().unwrap();
    let d = t.path().join("docs/specs/fde/sp-nospec");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("traceability.csv"), trace(&[])).unwrap();
    assert_undetermined(&pending(t.path()), "sp-nospec");
}

#[test]
fn one_broken_spec_leaves_no_partial_output() {
    // The broken spec on either side of the sound one in name order.
    for broken in ["aa-broken", "zz-broken"] {
        let t = TempDir::new().unwrap();
        put_spec(t.path(), "mm-sound", &spec_toml(&["R1"]), Some(&trace(&[])));
        assert_eq!(listed(&pending(t.path())), [no_green("mm-sound", "R1")]);
        put_spec(t.path(), broken, "[[requirement]\n", None);
        assert_undetermined(&pending(t.path()), broken);
    }
}
