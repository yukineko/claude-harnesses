// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! want 50234602: `fde spec pending [--root DIR]` lists the unmet spec
//! requirements of the specs tracked in `DIR/docs/specs/fde/*/`.
//!
//! A requirement is unmet when the `traceability.csv` next to its `spec.toml`
//! (the format `fde deliver` writes) has no GREEN row (column `結果` exactly
//! `合格`) for it. Output: one JSON object per line on stdout.
//! Re-running the traced tests is out of scope here.
//!
//! Run: `cargo test -p fde --test spec_pending_50234602_20261223`.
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

fn line(cells: &[&str]) -> String {
    let quoted: Vec<String> = cells
        .iter()
        .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
        .collect();
    format!("{}\r\n", quoted.join(","))
}

fn red(id: &str, ev: &str) -> String {
    line(&[id, "cargo test", "失敗を確認", "101", COMMIT, ev, ""])
}

fn green(id: &str, ev: &str) -> String {
    line(&[id, "cargo test", "合格", "0", COMMIT, ev, ""])
}

fn trace(rows: &[String]) -> String {
    format!("\u{feff}{}{}", line(&HEADER), rows.concat())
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

fn run_in(cwd: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("FDE_STATE_DIR", home.join("state"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
}

fn pending(root: &Path) -> Output {
    let home = TempDir::new().unwrap();
    run_in(
        home.path(),
        home.path(),
        &["spec", "pending", "--root", root.to_str().unwrap()],
    )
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

fn item(spec: &str, req: &str, reason: &str) -> Value {
    json!({"spec": spec, "req": req, "reason": reason})
}

/// Exit 2, and stderr names the spec directory that could not be judged.
/// (A usage error also exits 2, so the name is what tells the two apart.)
#[track_caller]
fn assert_undetermined(o: &Output, spec: &str) {
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(2), "stderr={err:?}");
    assert!(err.contains(spec), "stderr does not name {spec}: {err:?}");
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn only_the_requirement_without_a_green_row_is_listed() {
    let t = TempDir::new().unwrap();
    put_spec(
        t.path(),
        "sp-one",
        &spec_toml(&["R1", "R2"]),
        Some(&trace(&[
            red("R1", "EV-1"),
            green("R1", "EV-2"),
            red("R2", "EV-3"),
        ])),
    );
    assert_eq!(
        listed(&pending(t.path())),
        vec![item("sp-one", "R2", "no_green")]
    );
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn every_requirement_green_lists_nothing() {
    let t = TempDir::new().unwrap();
    put_spec(
        t.path(),
        "sp-done",
        &spec_toml(&["R1", "R2"]),
        Some(&trace(&[
            red("R1", "EV-1"),
            green("R1", "EV-2"),
            red("R2", "EV-3"),
            green("R2", "EV-4"),
        ])),
    );
    let o = pending(t.path());
    assert_eq!(listed(&o), Vec::<Value>::new());
    assert!(o.stdout.is_empty(), "nothing at all is printed");
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn a_repo_without_docs_specs_fde_lists_nothing() {
    let t = TempDir::new().unwrap();
    fs::create_dir_all(t.path().join("docs/specs")).unwrap();
    let o = pending(t.path());
    assert_eq!(listed(&o), Vec::<Value>::new());
    assert!(o.stdout.is_empty());
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn a_spec_without_traceability_lists_every_requirement_as_no_trace() {
    let t = TempDir::new().unwrap();
    put_spec(t.path(), "sp-new", &spec_toml(&["R1", "R2"]), None);
    // A second, traced spec: the same id there does not cover sp-new.
    put_spec(
        t.path(),
        "sp-old",
        &spec_toml(&["R1"]),
        Some(&trace(&[red("R1", "EV-1"), green("R1", "EV-2")])),
    );
    assert_eq!(
        listed(&pending(t.path())),
        vec![
            item("sp-new", "R1", "no_trace"),
            item("sp-new", "R2", "no_trace"),
        ]
    );
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn without_root_the_git_top_level_of_the_cwd_is_read() {
    let t = TempDir::new().unwrap();
    let home = TempDir::new().unwrap();
    let init = Command::new("git")
        .args(["init", "-q"])
        .current_dir(t.path())
        .status()
        .unwrap();
    assert!(init.success());
    put_spec(t.path(), "sp-top", &spec_toml(&["R1"]), None);
    let sub = t.path().join("a/b");
    fs::create_dir_all(&sub).unwrap();
    let o = run_in(&sub, home.path(), &["spec", "pending"]);
    assert_eq!(listed(&o), vec![item("sp-top", "R1", "no_trace")]);
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn an_unparsable_spec_toml_is_undetermined() {
    let t = TempDir::new().unwrap();
    put_spec(t.path(), "sp-broken", "[[requirement]\nid = ", None);
    assert_undetermined(&pending(t.path()), "sp-broken");
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn an_unreadable_spec_toml_is_undetermined() {
    let t = TempDir::new().unwrap();
    // A directory where the file is expected: reading it fails for any user.
    fs::create_dir_all(t.path().join("docs/specs/fde/sp-unread/spec.toml")).unwrap();
    assert_undetermined(&pending(t.path()), "sp-unread");
}

#[test]
#[ignore = "RED(50234602): `fde spec pending` does not exist yet"]
fn a_broken_traceability_csv_is_undetermined() {
    let broken = [
        // empty file: not even a header
        String::new(),
        // a header without the columns that decide GREEN
        format!("\u{feff}{}", line(&["foo", "bar"])),
        // a quoted cell that never ends
        format!("{}\"R1\",\"cargo test", trace(&[])),
        // a row with fewer cells than the header
        trace(&[line(&["R1", "cargo test", "合格"])]),
    ];
    for csv in broken {
        let t = TempDir::new().unwrap();
        put_spec(t.path(), "sp-csv", &spec_toml(&["R1"]), Some(&csv));
        assert_undetermined(&pending(t.path()), "sp-csv");
    }
}
