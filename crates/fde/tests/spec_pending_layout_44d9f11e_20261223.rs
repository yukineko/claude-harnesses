// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog 44d9f11e: `fde spec pending` / `fde spec refill` exit 2 on the real
//! tree because two on-disk layouts exist under `docs/specs/fde/<name>/` and
//! only one is read.
//!
//! Layout A (what `src/spec_pending.rs` reads; `deliver/record.rs` doc):
//!   `<name>/spec.toml` + `<name>/traceability.csv`  (e.g. `noarg-loop`)
//! Layout B (specforge + `fde deliver` output actually on disk, e.g.
//! `wants-order`, `fde-a1`): `<name>/specs/<name>.toml` +
//! `<name>/deliver/traceability.csv` + `specforge.toml`, `req.md`,
//! `verdict.json`, `draft.log`, `.scratch/`; no `spec.toml` at the dir root.
//!
//! Intended behaviour pinned here:
//! 1. a layout-B dir is read (requirements from `specs/<name>.toml`, met rows
//!    from `deliver/traceability.csv`), it must not make the command exit 2;
//! 2. `spec refill` on such a tree exits 0 and proposes the unmet requirement;
//! 3. a malformed spec file in either layout still exits 2 (fail-closed, GREEN
//!    guard);
//! 4. a dir with no spec in any known layout: CLAUDE.md section 3 says an
//!    unknown layout is undetermined, so exit 2 stays -- with ONE narrow
//!    exception, an EMPTY dir (no entries at all) is clearly not a spec dir
//!    and is skipped. A dir holding other files (notes, a half-drafted
//!    `specforge.toml`/`req.md` without a spec yet) is undetermined: exit 2.
//!    (A judgment call by the test author; recorded in the report.)
//!
//! Run: `cargo test -p fde --test spec_pending_layout_44d9f11e_20261223`.
//! Written by an independent test author (CLAUDE.md section 2(a)).

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn line(cells: &[&str]) -> String {
    let quoted: Vec<String> = cells
        .iter()
        .map(|c| format!("\"{}\"", c.replace('"', "\"\"")))
        .collect();
    format!("{}\r\n", quoted.join(","))
}

fn green_trace(ids: &[&str]) -> String {
    let mut s = format!(
        "\u{feff}{}",
        line(&[
            "要件ID",
            "試験コマンド",
            "結果",
            "終了コード",
            "コミット",
            "証跡ID",
            "kind"
        ])
    );
    for id in ids {
        s.push_str(&line(&[id, "cargo test", "合格", "0", COMMIT, "EV", ""]));
    }
    s
}

fn spec_body(ids: &[&str]) -> String {
    let mut s = String::from("[spec]\nid = \"x\"\ntitle = \"t\"\n\n");
    for id in ids {
        s.push_str(&format!(
            "[[requirement]]\nid = \"{id}\"\nstatement = \"statement of {id}\"\nacceptance = [\"a\"]\n\n"
        ));
    }
    s
}

/// Layout B, as specforge + deliver leave it.
fn put_layout_b(root: &Path, name: &str, ids: &[&str], green: Option<&[&str]>) {
    let d = root.join("docs/specs/fde").join(name);
    fs::create_dir_all(d.join("specs")).unwrap();
    fs::create_dir_all(d.join("deliver")).unwrap();
    fs::create_dir_all(d.join(".scratch/specforge")).unwrap();
    fs::write(d.join("specs").join(format!("{name}.toml")), spec_body(ids)).unwrap();
    fs::write(d.join("specforge.toml"), "x = 1\n").unwrap();
    fs::write(d.join("req.md"), "req\n").unwrap();
    fs::write(d.join("verdict.json"), "{}\n").unwrap();
    fs::write(d.join("draft.log"), "log\n").unwrap();
    if let Some(g) = green {
        fs::write(d.join("deliver/traceability.csv"), green_trace(g)).unwrap();
    }
}

/// Layout A.
fn put_layout_a(root: &Path, name: &str, ids: &[&str], green: &[&str]) {
    let d = root.join("docs/specs/fde").join(name);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("spec.toml"), spec_body(ids)).unwrap();
    fs::write(d.join("traceability.csv"), green_trace(green)).unwrap();
}

fn fde(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(args)
        .args(["--root", root.to_str().unwrap()])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap()
}

fn pending(root: &Path) -> Output {
    fde(root, &["spec", "pending"])
}

fn refill(root: &Path) -> Output {
    fde(root, &["spec", "refill"])
}

#[track_caller]
fn lines(o: &Output) -> Vec<Value> {
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(o.status.code(), Some(0), "stderr={err:?}");
    String::from_utf8(o.stdout.clone())
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad line {l:?}: {e}")))
        .collect()
}

// (1a) layout B with a trace: R1 met, R2 pending (reason no_green).
#[test]
fn pending_reads_a_layout_b_spec_and_its_deliver_trace() {
    let t = TempDir::new().unwrap();
    put_layout_b(t.path(), "sp-b", &["R1", "R2"], Some(&["R1"]));
    let v = lines(&pending(t.path()));
    assert_eq!(
        v,
        vec![json!({"spec":"sp-b","req":"R2","reason":"no_green"})]
    );
}

// (1b) layout B without a trace file: every requirement pending (no_trace).
#[test]
fn pending_layout_b_without_trace_lists_all_as_no_trace() {
    let t = TempDir::new().unwrap();
    put_layout_b(t.path(), "sp-b", &["R1", "R2"], None);
    let v = lines(&pending(t.path()));
    assert_eq!(
        v,
        vec![
            json!({"spec":"sp-b","req":"R1","reason":"no_trace"}),
            json!({"spec":"sp-b","req":"R2","reason":"no_trace"}),
        ]
    );
}

// (1c) a layout-B dir beside a working layout-A dir must not poison the run.
#[test]
fn pending_mixed_layouts_report_both() {
    let t = TempDir::new().unwrap();
    put_layout_a(t.path(), "sp-a", &["R1", "R2"], &["R1"]);
    put_layout_b(t.path(), "sp-b", &["R1"], Some(&[]));
    let v = lines(&pending(t.path()));
    assert_eq!(
        v,
        vec![
            json!({"spec":"sp-a","req":"R2","reason":"no_green"}),
            json!({"spec":"sp-b","req":"R1","reason":"no_green"}),
        ]
    );
}

// (2) refill on a tree containing a layout-B spec does not exit 2.
#[test]
fn refill_proposes_the_unmet_requirement_of_a_layout_b_spec() {
    let t = TempDir::new().unwrap();
    put_layout_b(t.path(), "sp-b", &["R1", "R2"], Some(&["R1"]));
    let o = refill(t.path());
    let v = lines(&o);
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(v[0]["action"], json!("want"), "{}", v[0]);
    assert_eq!(v[0]["spec"], json!("sp-b"), "{}", v[0]);
    assert_eq!(v[0]["req"], json!("R2"), "{}", v[0]);
}

// (3) fail-closed guards: malformed spec in either layout still exits 2.
#[test]
fn malformed_layout_a_spec_toml_still_exits_2() {
    let t = TempDir::new().unwrap();
    put_layout_a(t.path(), "sp-a", &["R1"], &[]);
    fs::write(
        t.path().join("docs/specs/fde/sp-a/spec.toml"),
        "[[requirement\n",
    )
    .unwrap();
    assert_eq!(pending(t.path()).status.code(), Some(2));
    assert_eq!(refill(t.path()).status.code(), Some(2));
}

#[test]
fn malformed_layout_b_spec_still_exits_2() {
    let t = TempDir::new().unwrap();
    put_layout_b(t.path(), "sp-b", &["R1"], Some(&[]));
    fs::write(
        t.path().join("docs/specs/fde/sp-b/specs/sp-b.toml"),
        "[[requirement\n",
    )
    .unwrap();
    let o = pending(t.path());
    assert_eq!(o.status.code(), Some(2), "{o:?}");
    assert_eq!(refill(t.path()).status.code(), Some(2));
}

// (4a) a dir holding something that is not a known spec layout is
// undetermined, never silently skipped.
#[test]
fn a_dir_with_unknown_content_exits_2() {
    let t = TempDir::new().unwrap();
    put_layout_a(t.path(), "sp-a", &["R1"], &[]);
    let d = t.path().join("docs/specs/fde/mystery");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("notes.txt"), "?\n").unwrap();
    assert_eq!(pending(t.path()).status.code(), Some(2));
}

// (4b) a half-drafted dir (specforge.toml/req.md but no spec yet) is also
// undetermined: the spec may still arrive, and skipping it hides it.
#[test]
fn a_draft_dir_without_a_spec_exits_2() {
    let t = TempDir::new().unwrap();
    let d = t.path().join("docs/specs/fde/draft");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("specforge.toml"), "x = 1\n").unwrap();
    fs::write(d.join("req.md"), "req\n").unwrap();
    assert_eq!(pending(t.path()).status.code(), Some(2));
}

// (4c) an EMPTY dir is clearly not a spec dir: skipped, the rest is judged.
#[test]
fn an_empty_dir_is_skipped() {
    let t = TempDir::new().unwrap();
    put_layout_a(t.path(), "sp-a", &["R1"], &[]);
    fs::create_dir_all(t.path().join("docs/specs/fde/empty")).unwrap();
    let v = lines(&pending(t.path()));
    assert_eq!(
        v,
        vec![json!({"spec":"sp-a","req":"R1","reason":"no_green"})]
    );
}
