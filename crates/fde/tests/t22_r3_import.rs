// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t22 R3: `fde evidence import --file FILE [TARGET]` merges another
//! machine's evidence records (all or nothing).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)); the
//! implementer must not edit these tests to pass.
//! Run: `cargo test -p fde --test t22_r3_import`.
//!
//! Machine A / B: separate `FDE_STATE_DIR`s over the SAME repo. Machine B is
//! the fixture under test (`deliver_support::Fx`, Linux). Machine A is only a
//! source of values (`fingerprint`, `ratified_head`): its records are never
//! produced by a real macOS run. The export file is built here, in the shape
//! R2's `fde evidence export` is assumed to write (see `doc`):
//!
//! ```text
//! { "schema": 1, "spec_fingerprint": <A's spec sha256>, "ratified_head": <A's>,
//!   "os": "macos", "hostname": "mac-a", "fde_version": "...",
//!   "exported_at": <unix secs>,
//!   "records": [ { "req", "kind": "red|green|pass", "cmd", "exit_code",
//!                  "head", "dirty", "os", "recorded_at", "author",
//!                  "confinement", "cmd_redacted", "tdd_task" (12 keys; author, confinement and
//!                  tdd_task are null when absent; no per-record fingerprint) } ... ] }
//! ```
//!
//! An imported ledger record is expected to carry
//! `imported_from = { os, hostname, fde_version, ratified_head, sha256 }`
//! (sha256 = hex sha256 of the file bytes) and B's own `fingerprint` /
//! `ratified_head`.
//!
//! Every refusal test first imports a valid control file (requirement R5) so
//! that "the subcommand exists" is observed, then asserts the refused import
//! left the WHOLE state dir byte-for-byte unchanged.
//!
//! Not covered (cannot be driven from a test here): "current OS cannot be
//! determined (platforms.rs returns None) imports nothing" (the build target's
//! OS cannot be changed); "git cannot answer (shallow) exits 2" (no portable
//! way to make `git merge-base --is-ancestor` fail rather than answer no);
//! A9 for the host name inside the review entry of a *different* machine is
//! covered by the postreview test only.

mod common;
mod deliver_support;
mod forget2_support;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use common::{
    code, fde_bin, git, parse_resolved, run_fde, show, snapshot_files, stderr, stdout, Engagement,
    TempPlace, TempRepo,
};
use deliver_support::{green, out_dir, red, sha256_hex, FakeOverwatch, Fx, OwMode};
use forget2_support::{assert_allowed, assert_denied, bash};
use serde_json::{json, Value};

const NOT_LINUX: &str =
    "fde-t22 import tests assume the machine under test is Linux (macos is the foreign OS)";

// ---------------------------------------------------------------- fixtures

fn spec_text(reqs: &[(&str, Option<&str>)]) -> String {
    let mut s = String::from("[spec]\nid = \"fixture\"\ntitle = \"fixture spec\"\n");
    for (id, platforms) in reqs {
        s.push_str(&format!(
            "\n[[requirement]]\nid = \"{id}\"\nstatement = \"statement of {id}\"\nacceptance = [\"observable for {id}\"]\n"
        ));
        if let Some(p) = platforms {
            s.push_str(&format!("platforms = {p}\n"));
        }
    }
    s
}

/// R1 macos-only (importable), R2 no platforms, R3 linux+macos, R4 linux-only,
/// R5 macos-only (the control requirement), R6 macos-only.
fn spec_full() -> String {
    spec_text(&[
        ("R1", Some("[\"macos\"]")),
        ("R2", None),
        ("R3", Some("[\"linux\", \"macos\"]")),
        ("R4", Some("[\"linux\"]")),
        ("R5", Some("[\"macos\"]")),
        ("R6", Some("[\"macos\"]")),
    ])
}

/// Small spec for the tests whose `fde report` must reach exit 0.
fn spec_small() -> String {
    spec_text(&[("R1", Some("[\"macos\"]")), ("R2", None)])
}

struct M {
    fx: Fx,
    files: TempPlace,
}

fn machine(spec: &str) -> M {
    M {
        fx: Fx::human(spec),
        files: TempPlace::new("fde-t22-files-"),
    }
}

/// One record in the export shape (os macos, as machine A would record it).
fn rec(m: &M, req: &str, kind: &str, cmd: &str, author: &str) -> Value {
    let exit = if kind == "red" { 1 } else { 0 };
    json!({
        "req": req, "kind": kind, "cmd": cmd, "exit_code": exit,
        "head": m.fx.head(), "dirty": false,
        "os": "macos", "recorded_at": 1_765_000_000u64,
        "author": author, "confinement": "undetected",
        "cmd_redacted": false, "tdd_task": null,
    })
}

/// RED then GREEN of `req`, same CMD, different authors.
fn pair(m: &M, req: &str) -> Vec<Value> {
    let cmd = format!("test -f flag-{req}");
    vec![
        rec(m, req, "red", &cmd, "author-red"),
        rec(m, req, "green", &cmd, "author-green"),
    ]
}

/// A well-formed export document for machine B's current ratification (the
/// spec is the same, so A and B share the fingerprint).
fn doc(m: &M, records: Vec<Value>) -> Value {
    json!({
        "schema": 1,
        "spec_fingerprint": m.fx.spec_fp(),
        "ratified_head": m.fx.ratification()["head"],
        "os": "macos",
        "hostname": "mac-a",
        "fde_version": "0.0.0-test",
        "exported_at": 1_765_000_100u64,
        "records": records,
    })
}

fn put(m: &M, name: &str, v: &Value) -> PathBuf {
    let p = m.files.path.join(name);
    fs::write(&p, serde_json::to_vec_pretty(v).unwrap()).unwrap();
    p
}

fn import(m: &M, file: &Path) -> Output {
    m.fx.fde(&["evidence", "import", "--file", file.to_str().unwrap()])
}

fn ledger_records(m: &M) -> Vec<Value> {
    let p = m.fx.ledger_path();
    if !p.exists() {
        return Vec::new();
    }
    let l: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    l["records"].as_array().cloned().unwrap_or_default()
}

fn imported_records(m: &M) -> Vec<Value> {
    ledger_records(m)
        .into_iter()
        .filter(|r| r.get("imported_from").is_some())
        .collect()
}

/// Premise for every refusal test: a valid import of R5 works (so a later
/// "refused" is the import's verdict, not a missing subcommand).
fn control(m: &M) {
    let mut d = doc(m, pair(m, "R5"));
    d["hostname"] = json!("ctl-host");
    let p = put(m, "control.json", &d);
    let out = import(m, &p);
    assert_eq!(
        code(&out),
        Some(0),
        "control import (R5) must succeed: {}",
        show(&out)
    );
    assert_eq!(
        imported_records(m).len(),
        2,
        "control: two imported records"
    );
}

/// The import exits `want` and leaves the state dir byte-for-byte unchanged.
fn assert_refused(m: &M, file: &Path, want: i32, what: &str) {
    let before = snapshot_files(&m.fx.state);
    let out = import(m, file);
    assert_eq!(code(&out), Some(want), "{what}: exit code: {}", show(&out));
    let after = snapshot_files(&m.fx.state);
    assert_eq!(before, after, "{what}: the state dir must be unchanged");
}

fn refuse_doc(m: &M, name: &str, d: &Value, want: i32, what: &str) {
    let p = put(m, name, d);
    assert_refused(m, &p, want, what);
}

fn report_text(m: &M) -> String {
    let o = m.fx.fde(&["report"]);
    format!("{}\n{}", stdout(&o), stderr(&o))
}

/// The `取り込んだ記録` section of a report: its header line and the indented
/// lines that follow.
fn imported_section(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for l in text.lines() {
        if l.contains("取り込んだ記録") {
            inside = true;
            out.push_str(l);
            out.push('\n');
        } else if inside && l.starts_with(char::is_whitespace) && !l.trim().is_empty() {
            out.push_str(l);
            out.push('\n');
        } else {
            inside = false;
        }
    }
    out
}

// ------------------------------------------------------------------- ac 0

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac0_roundtrip_from_machine_a_counts_as_red_then_green_with_origin() {
    let _ = NOT_LINUX;
    let m = machine(&spec_small());
    // Machine A: another state dir over the same repo, same spec, ratified.
    let a = TempPlace::new("fde-t22-state-a-");
    let spec = m.fx.spec.to_str().unwrap().to_string();
    let o = run_fde(&m.fx.root, &a.path, &["begin", "--spec", &spec]);
    assert_eq!(code(&o), Some(0), "premise: A begin: {}", show(&o));
    let o = run_fde(&m.fx.root, &a.path, &["ratify", "--spec", &spec]);
    assert_eq!(code(&o), Some(0), "premise: A ratify: {}", show(&o));
    let (_, akey) = parse_resolved(&run_fde(&m.fx.root, &a.path, &["resolve"]));
    let arat: Value = serde_json::from_slice(
        &fs::read(crate::common::target_dir_of(&a.path, akey).join("ratification.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        arat["fingerprint"].as_str().unwrap(),
        m.fx.spec_fp(),
        "premise: A and B ratified the same spec"
    );
    // B's local R2 evidence (a requirement without platforms needs a local record).
    m.fx.append(&[red("R2", "c2"), green("R2", "c2")]);
    // A's export (hand-built, see the module doc).
    let mut d = doc(&m, pair(&m, "R1"));
    d["spec_fingerprint"] = arat["fingerprint"].clone();
    d["ratified_head"] = arat["head"].clone();
    let f = put(&m, "from-a.json", &d);
    let before = report_text(&m);
    assert!(
        !before.contains("R1: RED then GREEN"),
        "premise: R1 not done on B: {before}"
    );
    let out = import(&m, &f);
    assert_eq!(code(&out), Some(0), "import: {}", show(&out));
    let r = m.fx.fde(&["report"]);
    let text = format!("{}\n{}", stdout(&r), stderr(&r));
    assert!(
        text.contains("R1: RED then GREEN"),
        "R1 must be RED then GREEN: {text}"
    );
    assert!(text.contains("macos"), "report shows the origin os: {text}");
    assert!(
        text.contains("mac-a"),
        "report shows the origin host name: {text}"
    );
    assert_eq!(code(&r), Some(0), "all requirements done: {text}");
    let imp = imported_records(&m);
    assert_eq!(imp.len(), 2, "two imported records");
    for r in &imp {
        assert_eq!(r["imported_from"]["os"], json!("macos"));
        assert_eq!(r["imported_from"]["hostname"], json!("mac-a"));
    }
}

// ------------------------------------------------------------------- ac 1

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac1_requirement_without_platforms_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let d = doc(&m, pair(&m, "R2"));
    refuse_doc(&m, "no-platforms.json", &d, 1, "R2 has no platforms");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac1_requirement_whose_platforms_include_the_current_os_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    // R3 = ["linux","macos"], R4 = ["linux"]; the records claim os macos.
    for req in ["R3", "R4"] {
        let d = doc(&m, pair(&m, req));
        refuse_doc(
            &m,
            &format!("native-{req}.json"),
            &d,
            1,
            &format!("{req} lists linux"),
        );
    }
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac1_one_native_record_among_valid_ones_refuses_the_whole_file() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs.push(rec(&m, "R2", "red", "c2", "a1"));
    let d = doc(&m, recs);
    refuse_doc(
        &m,
        "mixed.json",
        &d,
        1,
        "all or nothing: R1 pair + R2 record",
    );
    assert!(
        imported_records(&m).iter().all(|r| r["req"] == json!("R5")),
        "no R1 record may have been imported"
    );
}

// ------------------------------------------------------------------- ac 2

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac2_record_os_outside_the_requirement_platforms_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    // R1 platforms = ["macos"]; the record says freebsd.
    let mut recs = pair(&m, "R1");
    recs[0]["os"] = json!("freebsd");
    let mut d = doc(&m, recs);
    d["os"] = json!("freebsd");
    refuse_doc(&m, "os-outside.json", &d, 1, "record os not in platforms");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac2_record_os_equal_to_the_current_os_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[1]["os"] = json!(std::env::consts::OS);
    let d = doc(&m, recs);
    refuse_doc(
        &m,
        "os-native.json",
        &d,
        1,
        "record os equals the current OS",
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac2_record_os_unknown_or_missing_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[0]["os"] = json!("unknown");
    let d = doc(&m, recs);
    refuse_doc(&m, "os-unknown.json", &d, 1, "record os unknown");
    let mut recs = pair(&m, "R1");
    recs[1].as_object_mut().unwrap().remove("os");
    let d = doc(&m, recs);
    refuse_doc(&m, "os-missing.json", &d, 1, "record os missing");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac2_file_os_disagreeing_with_the_record_os_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut d = doc(&m, pair(&m, "R1"));
    d["os"] = json!("linux"); // records say macos
    refuse_doc(&m, "file-os.json", &d, 1, "file os differs from record os");
}

// ------------------------------------------------------------------- ac 4

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac4_a_requirement_missing_from_the_ratified_spec_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs.extend(pair(&m, "R9"));
    let d = doc(&m, recs);
    refuse_doc(&m, "unknown-req.json", &d, 1, "R9 is not in the spec");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac4_a_spec_fingerprint_different_from_the_current_ratification_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut d = doc(&m, pair(&m, "R1"));
    d["spec_fingerprint"] = json!("0".repeat(64));
    refuse_doc(&m, "fingerprint.json", &d, 1, "fingerprint differs");
}

// ------------------------------------------------------------------- ac 5

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac5_a_head_that_is_not_a_commit_of_the_repo_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[0]["head"] = json!("1234567890abcdef1234567890abcdef12345678");
    let d = doc(&m, recs);
    refuse_doc(&m, "head-unknown.json", &d, 1, "head is not in the repo");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac5_a_head_that_is_not_a_descendant_of_the_ratified_head_is_refused() {
    let m = machine(&spec_full());
    let h0 = m.fx.head();
    m.fx.commit_empty("c1");
    m.fx.reratify_with_change(); // B ratifies again, at the later HEAD
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[0]["head"] = json!(h0); // before B's ratification head
    let d = doc(&m, recs);
    refuse_doc(
        &m,
        "head-before-ratification.json",
        &d,
        1,
        "head predates B's ratified head",
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac5_a_head_that_is_not_an_ancestor_of_the_current_head_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    // A commit that exists in the repo but is a child of HEAD that no ref
    // reaches: HEAD is not its descendant, so it is not "<= current HEAD".
    let ahead = git(
        &m.fx.root,
        &["commit-tree", "HEAD^{tree}", "-p", "HEAD", "-m", "ahead"],
    )
    .trim()
    .to_string();
    let mut recs = pair(&m, "R1");
    recs[1]["head"] = json!(ahead);
    let d = doc(&m, recs);
    refuse_doc(
        &m,
        "head-ahead.json",
        &d,
        1,
        "head is ahead of the current HEAD",
    );
}

// ------------------------------------------------------------------- ac 6

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac6_kind_and_exit_code_that_disagree_are_refused() {
    let m = machine(&spec_full());
    control(&m);
    // RED with exit 0.
    let mut recs = pair(&m, "R1");
    recs[0]["exit_code"] = json!(0);
    refuse_doc(&m, "red-0.json", &doc(&m, recs), 1, "RED with exit_code 0");
    // GREEN with a non-zero exit.
    let mut recs = pair(&m, "R1");
    recs[1]["exit_code"] = json!(3);
    refuse_doc(
        &m,
        "green-3.json",
        &doc(&m, recs),
        1,
        "GREEN with exit_code 3",
    );
    // PASS with a non-zero exit.
    let mut recs = vec![rec(&m, "R1", "pass", "c", "a")];
    recs[0]["exit_code"] = json!(1);
    refuse_doc(
        &m,
        "pass-1.json",
        &doc(&m, recs),
        1,
        "PASS with exit_code 1",
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac6_a_record_without_an_author_or_with_an_empty_one_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[0]["author"] = Value::Null;
    refuse_doc(
        &m,
        "author-missing.json",
        &doc(&m, recs),
        1,
        "author missing",
    );
    for empty in ["", "   "] {
        let mut recs = pair(&m, "R1");
        recs[1]["author"] = json!(empty);
        refuse_doc(
            &m,
            "author-empty.json",
            &doc(&m, recs),
            1,
            &format!("author {empty:?}"),
        );
    }
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac6_a_green_by_the_author_of_the_red_in_the_same_file_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[1]["author"] = recs[0]["author"].clone();
    refuse_doc(
        &m,
        "same-author.json",
        &doc(&m, recs),
        1,
        "GREEN author == RED author",
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac6_a_green_by_the_author_of_an_already_imported_red_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let cmd = "test -f flag-R1";
    let first = doc(&m, vec![rec(&m, "R1", "red", cmd, "same-person")]);
    let p = put(&m, "red-only.json", &first);
    assert_eq!(code(&import(&m, &p)), Some(0), "premise: RED alone imports");
    let second = doc(&m, vec![rec(&m, "R1", "green", cmd, "same-person")]);
    refuse_doc(
        &m,
        "green-later.json",
        &second,
        1,
        "GREEN author == imported RED author",
    );
}

// ------------------------------------------------------------------- ac 7

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac7_a_redacted_cmd_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let mut recs = pair(&m, "R1");
    recs[0]["cmd_redacted"] = json!(true);
    refuse_doc(&m, "redacted.json", &doc(&m, recs), 1, "cmd_redacted: true");
}

// ------------------------------------------------------------------- ac 8

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac8_imported_records_carry_b_fingerprint_b_ratified_head_and_the_origin() {
    let m = machine(&spec_small());
    let mut d = doc(&m, pair(&m, "R1"));
    d["ratified_head"] = json!("0".repeat(40)); // A's head differs from B's (A6)
    let f = put(&m, "origin.json", &d);
    let sha = sha256_hex(&fs::read(&f).unwrap());
    let out = import(&m, &f);
    assert_eq!(code(&out), Some(0), "import: {}", show(&out));
    let rat = m.fx.ratification();
    let imp = imported_records(&m);
    assert_eq!(imp.len(), 2);
    for (r, src) in imp.iter().zip(d["records"].as_array().unwrap()) {
        assert_eq!(r["fingerprint"], json!(m.fx.spec_fp()), "B's fingerprint");
        assert_eq!(
            r["ratified_head"], rat["head"],
            "B's ratified_head, not A's"
        );
        for k in [
            "req",
            "kind",
            "cmd",
            "exit_code",
            "head",
            "dirty",
            "os",
            "recorded_at",
            "author",
            "confinement",
        ] {
            assert_eq!(r[k], src[k], "field {k} preserved");
        }
        let o = &r["imported_from"];
        assert_eq!(o["os"], json!("macos"));
        assert_eq!(o["hostname"], json!("mac-a"));
        assert_eq!(o["fde_version"], json!("0.0.0-test"));
        assert_eq!(
            o["ratified_head"],
            json!("0".repeat(40)),
            "A's head kept for display"
        );
        assert_eq!(o["sha256"], json!(sha), "sha256 of the file bytes");
    }
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac8_a_history_the_ledger_cannot_evaluate_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    // RED followed by PASS of the same requirement: an order contradiction.
    let recs = vec![
        rec(&m, "R1", "red", "c", "a1"),
        rec(&m, "R1", "pass", "c", "a2"),
    ];
    refuse_doc(&m, "red-then-pass.json", &doc(&m, recs), 1, "RED then PASS");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac8_records_are_appended_after_the_existing_ones_in_file_order() {
    let m = machine(&spec_full());
    m.fx.append(&[red("R2", "c2"), green("R2", "c2")]);
    let before = ledger_records(&m);
    assert_eq!(before.len(), 2, "premise: two local records");
    let mut recs = pair(&m, "R1");
    recs.extend(pair(&m, "R6"));
    let f = put(&m, "two-reqs.json", &doc(&m, recs.clone()));
    let out = import(&m, &f);
    assert_eq!(code(&out), Some(0), "import: {}", show(&out));
    let after = ledger_records(&m);
    assert_eq!(after.len(), before.len() + 4);
    for (i, b) in before.iter().enumerate() {
        for k in ["req", "kind", "cmd", "exit_code", "head", "fingerprint"] {
            assert_eq!(
                after[i][k], b[k],
                "existing record {i} field {k} is untouched"
            );
        }
        assert!(
            after[i].get("imported_from").is_none(),
            "existing record {i} not marked imported"
        );
    }
    let tail: Vec<(String, String)> = after[before.len()..]
        .iter()
        .map(|r| {
            (
                r["req"].as_str().unwrap().into(),
                r["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    let want: Vec<(String, String)> = recs
        .iter()
        .map(|r| {
            (
                r["req"].as_str().unwrap().into(),
                r["kind"].as_str().unwrap().into(),
            )
        })
        .collect();
    assert_eq!(tail, want, "file order");
}

// ------------------------------------------------------------------- ac 9

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_a_file_with_zero_records_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    refuse_doc(&m, "empty.json", &doc(&m, vec![]), 1, "zero records");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_broken_json_is_undeterminable() {
    let m = machine(&spec_full());
    control(&m);
    let p = m.files.path.join("broken.json");
    fs::write(&p, b"{\"schema\": 1, \"records\": [").unwrap();
    assert_refused(&m, &p, 2, "truncated JSON");
    fs::write(&p, b"").unwrap();
    assert_refused(&m, &p, 2, "empty file");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_an_unknown_schema_is_undeterminable() {
    let m = machine(&spec_full());
    control(&m);
    let mut d = doc(&m, pair(&m, "R1"));
    d["schema"] = json!(99);
    refuse_doc(&m, "schema-99.json", &d, 2, "unknown schema");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_a_missing_or_unreadable_file_is_undeterminable() {
    let m = machine(&spec_full());
    control(&m);
    assert_refused(&m, &m.files.path.join("absent.json"), 2, "missing file");
    let d = doc(&m, pair(&m, "R1"));
    let p = put(&m, "noperm.json", &d);
    fs::set_permissions(&p, fs::Permissions::from_mode(0o000)).unwrap();
    let readable_anyway = fs::read(&p).is_ok(); // running as root
    if !readable_anyway {
        assert_refused(&m, &p, 2, "unreadable file");
    }
    fs::set_permissions(&p, fs::Permissions::from_mode(0o644)).unwrap();
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_a_file_that_is_not_regular_is_undeterminable() {
    let m = machine(&spec_full());
    control(&m);
    // directory
    let dir = m.files.path.join("a-dir");
    fs::create_dir(&dir).unwrap();
    assert_refused(&m, &dir, 2, "directory");
    // symlink to a valid file
    let real = put(&m, "real.json", &doc(&m, pair(&m, "R1")));
    let link = m.files.path.join("link.json");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_refused(&m, &link, 2, "symlink to a valid export");
    // FIFO (opening it for read would block forever: bounded wait)
    let fifo = m.files.path.join("fifo.json");
    let st = Command::new("mkfifo").arg(&fifo).status().expect("mkfifo");
    assert!(st.success(), "premise: mkfifo");
    let before = snapshot_files(&m.fx.state);
    let mut c = Command::new(fde_bin());
    c.current_dir(&m.fx.root)
        .args(["evidence", "import", "--file", fifo.to_str().unwrap()])
        .env("FDE_STATE_DIR", &m.fx.state)
        .env("CLAUDE_CODE_SESSION_ID", common::TEST_SESSION_ID)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn fde");
    let t0 = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break Some(s);
        }
        if t0.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let status = status.expect("import must not block on a FIFO");
    assert_eq!(status.code(), Some(2), "FIFO: exit code");
    assert_eq!(
        before,
        snapshot_files(&m.fx.state),
        "FIFO: state dir unchanged"
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_a_file_over_16_mib_is_undeterminable() {
    let m = machine(&spec_full());
    control(&m);
    let mut bytes = serde_json::to_vec(&doc(&m, pair(&m, "R1"))).unwrap();
    bytes.resize(16 * 1024 * 1024 + 1, b' '); // valid JSON followed by spaces
    let p = m.files.path.join("huge.json");
    fs::write(&p, &bytes).unwrap();
    assert_refused(&m, &p, 2, "16 MiB + 1 byte");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_a_file_inside_the_state_dir_is_refused() {
    let m = machine(&spec_full());
    control(&m);
    let p = m.fx.state.join("export-in-state.json");
    fs::write(
        &p,
        serde_json::to_vec_pretty(&doc(&m, pair(&m, "R1"))).unwrap(),
    )
    .unwrap();
    assert_refused(&m, &p, 1, "--file inside the state dir");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac9_an_unratified_or_unregistered_target_is_refused() {
    let files = TempPlace::new("fde-t22-files-");
    let d = json!({
        "schema": 1, "spec_fingerprint": "0".repeat(64), "ratified_head": "0".repeat(40),
        "os": "macos", "hostname": "mac-a", "fde_version": "0.0.0-test",
        "exported_at": 1_765_000_100u64,
        "records": [{
            "req": "R1", "kind": "red", "cmd": "c", "exit_code": 1,
            "head": "0".repeat(40), "dirty": false, "os": "macos",
            "recorded_at": 1_765_000_000u64, "author": "a", "confinement": "undetected",
            "cmd_redacted": false, "tdd_task": null
        }]
    });
    let f = files.path.join("x.json");
    fs::write(&f, serde_json::to_vec_pretty(&d).unwrap()).unwrap();
    // unregistered
    let repo = TempRepo::new();
    let st = TempPlace::new("fde-t22-state-");
    let out = run_fde(
        &repo.root,
        &st.path,
        &["evidence", "import", "--file", f.to_str().unwrap()],
    );
    assert_eq!(code(&out), Some(1), "unregistered target: {}", show(&out));
    assert!(
        snapshot_files(&st.path).is_empty(),
        "unregistered: nothing written"
    );
    // registered, not ratified
    let e = Engagement::new(&[("R1", "x")]);
    e.begin();
    let before = snapshot_files(&e.state.path);
    let out = e.fde(&["evidence", "import", "--file", f.to_str().unwrap()]);
    assert_eq!(code(&out), Some(1), "unratified target: {}", show(&out));
    assert_eq!(
        before,
        snapshot_files(&e.state.path),
        "unratified: state dir unchanged"
    );
}

// ------------------------------------------------------------------ ac 10

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac10_importing_the_same_file_twice_adds_nothing_the_second_time() {
    let m = machine(&spec_full());
    let f = put(&m, "once.json", &doc(&m, pair(&m, "R1")));
    assert_eq!(code(&import(&m, &f)), Some(0), "first import");
    let n = ledger_records(&m).len();
    assert_eq!(n, 2, "premise: two records");
    let out = import(&m, &f);
    assert_eq!(code(&out), Some(0), "second import exits 0: {}", show(&out));
    assert_eq!(ledger_records(&m).len(), n, "no increase");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac10_a_partly_imported_file_adds_only_the_new_records() {
    let m = machine(&spec_full());
    let recs = pair(&m, "R1");
    let f1 = put(&m, "red.json", &doc(&m, vec![recs[0].clone()]));
    assert_eq!(code(&import(&m, &f1)), Some(0), "first import (RED only)");
    let f2 = put(&m, "both.json", &doc(&m, recs));
    let out = import(&m, &f2);
    assert_eq!(code(&out), Some(0), "second import: {}", show(&out));
    let l = ledger_records(&m);
    assert_eq!(l.len(), 2, "RED once, GREEN once");
    assert_eq!(l[0]["kind"], json!("red"));
    assert_eq!(l[1]["kind"], json!("green"));
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac10_the_duplicate_key_includes_the_source_host_name() {
    let m = machine(&spec_full());
    let recs = vec![rec(&m, "R1", "pass", "c", "a1")];
    let f1 = put(&m, "host-a.json", &doc(&m, recs.clone()));
    assert_eq!(code(&import(&m, &f1)), Some(0), "first import");
    let mut d = doc(&m, recs);
    d["hostname"] = json!("mac-b");
    let f2 = put(&m, "host-b.json", &d);
    let out = import(&m, &f2);
    assert_eq!(
        code(&out),
        Some(0),
        "same record from another host: {}",
        show(&out)
    );
    let l = ledger_records(&m);
    assert_eq!(l.len(), 2, "a record from another host is not a duplicate");
    assert_eq!(l[1]["imported_from"]["hostname"], json!("mac-b"));
}

// ------------------------------------------------------------------ ac 11

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac11_a_failed_write_leaves_the_ledger_as_it_was() {
    let m = machine(&spec_full());
    control(&m);
    let dir = m.fx.target_dir();
    let probe = dir.join(".t22-probe");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let root_user = fs::write(&probe, b"x").is_ok();
    if root_user {
        let _ = fs::remove_file(&probe);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        return; // permission bits do not bind this user: cannot make the write fail
    }
    let before = snapshot_files(&m.fx.state);
    let f = put(&m, "ro.json", &doc(&m, pair(&m, "R1")));
    let out = import(&m, &f);
    let after = snapshot_files(&m.fx.state);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    assert_ne!(
        code(&out),
        Some(0),
        "the import cannot have succeeded: {}",
        show(&out)
    );
    assert_eq!(
        before, after,
        "ledger (and the rest of the state dir) as before, no temp leftovers"
    );
}

// ------------------------------------------------------------------ ac 12

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac12_report_states_the_imported_records_as_self_declared_and_lists_the_requirements() {
    let m = machine(&spec_small());
    m.fx.append(&[red("R2", "c2"), green("R2", "c2")]);
    let f = put(&m, "r1.json", &doc(&m, pair(&m, "R1")));
    assert_eq!(code(&import(&m, &f)), Some(0), "premise: import");
    let text = report_text(&m);
    assert!(
        text.contains("取り込んだ記録: 2 件"),
        "report must count the imported records: {text}"
    );
    assert!(
        text.contains("自己申告"),
        "report says self-declared: {text}"
    );
    assert!(
        text.contains("fde は書き出し元での実行を確かめていない"),
        "report says fde did not verify the run: {text}"
    );
    let sec = imported_section(&text);
    assert!(
        sec.contains("R1"),
        "the section lists R1 (completed thanks to the import): {sec}"
    );
    assert!(
        !sec.contains("R2"),
        "R2 completed locally, not by import: {sec}"
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac12_report_without_an_import_has_no_imported_section() {
    let m = machine(&spec_small());
    m.fx.append(&[red("R2", "c2"), green("R2", "c2")]);
    let text = report_text(&m);
    assert!(
        text.contains("R2: RED then GREEN"),
        "control: the report is readable: {text}"
    );
    assert!(
        !text.contains("取り込んだ記録"),
        "no imported records, no section: {text}"
    );
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac12_postreview_entry_carries_count_requirements_and_the_origin() {
    let fx = Fx::delegated(&spec_small());
    let m = M {
        fx,
        files: TempPlace::new("fde-t22-files-"),
    };
    m.fx.append(&[red("R2", "c2"), green("R2", "c2")]);
    let f = put(&m, "r1.json", &doc(&m, pair(&m, "R1")));
    assert_eq!(code(&import(&m, &f)), Some(0), "premise: import");
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r =
        m.fx.run(&m.fx.root, &["report"], &[("PATH", &ow.path_env())]);
    assert_eq!(code(&r), Some(0), "report: {}", show(&r));
    let entries = ow.entries("fde-deliver");
    assert_eq!(entries.len(), 1, "one completion review entry");
    let t = entries[0].text();
    assert!(
        t.contains("取り込んだ記録"),
        "entry names the imported records: {t}"
    );
    assert!(t.contains("2 件"), "entry carries the count: {t}");
    assert!(t.contains("R1"), "entry names the requirement: {t}");
    assert!(t.contains("macos"), "entry names the origin os: {t}");
    assert!(t.contains("mac-a"), "entry names the origin host: {t}");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac12_deliver_names_the_origin_os_and_never_the_host_name() {
    let m = machine(&spec_small());
    m.fx.append(&[red("R2", "c2"), green("R2", "c2")]);
    let f = put(&m, "r1.json", &doc(&m, pair(&m, "R1")));
    assert_eq!(code(&import(&m, &f)), Some(0), "premise: import");
    let od = out_dir();
    let o = m.fx.deliver(&od.path);
    assert_eq!(code(&o), Some(0), "deliver: {}", show(&o));
    let mut all = String::new();
    for name in ["test-spec.md", "test-report.md", "traceability.csv"] {
        let t = fs::read_to_string(od.path.join(name)).unwrap();
        assert!(!t.contains("mac-a"), "{name} must not carry the host name");
        all.push_str(&t);
    }
    assert!(
        all.contains("取り込み（OS: macos）"),
        "documents say where records came from: {all}"
    );
}

// ------------------------------------------------------------------ ac 13

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_ac13_an_imported_record_is_evidence_so_the_owner_cannot_forget() {
    let m = machine(&spec_small());
    // Control: with zero evidence the gate lets the registering project forget.
    assert_allowed(
        &bash(&m.fx, &m.fx.root, "fde forget"),
        "zero evidence: forget is allowed",
    );
    let f = put(&m, "r1.json", &doc(&m, pair(&m, "R1")));
    assert_eq!(code(&import(&m, &f)), Some(0), "premise: import");
    assert_denied(
        &bash(&m.fx, &m.fx.root, "fde forget"),
        "an imported record counts as evidence",
    );
}

// -------------------------------------------------------------------- A10

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "fde-t22: Linux is machine B")]
fn r3_a10_tdd_task_is_kept_for_display_and_no_tdd_oracle_is_demanded() {
    let m = machine(&spec_full());
    let mut recs = pair(&m, "R1");
    recs[1]["tdd_task"] = json!("task-from-a");
    let f = put(&m, "tdd.json", &doc(&m, recs));
    let out = import(&m, &f);
    assert_eq!(
        code(&out),
        Some(0),
        "import with a tdd_task: {}",
        show(&out)
    );
    let l = imported_records(&m);
    assert_eq!(l.len(), 2);
    assert_eq!(l[1]["tdd_task"], json!("task-from-a"));
}
