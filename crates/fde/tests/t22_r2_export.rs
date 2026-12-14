// fde-t22 R2 (`fde evidence export --out FILE [TARGET]`) contract tests.
// Integration-test helper: unwrap/expect/panic are intended here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! Fixture: ledgers are written DIRECTLY (deliver_support::Fx::append, then
//! patched to schema 4 with the `os` / `recorded_at` / `author` / `tdd_task`
//! keys that R1 adds); `fde evidence` is never called. All state lives in temp
//! dirs.
//!
//! Export file contract assumed by these tests (the spec fixes the field list,
//! not the key spelling; the implementer must use exactly these keys):
//!   top level: `schema` (int), `spec_fingerprint` (string, = ratification
//!   fingerprint), `ratified_head`, `os`, `hostname`, `fde_version`,
//!   `exported_at` (unix seconds, int), `records` (array).
//!   record: `req`, `kind` ("red"/"green"/"pass"), `cmd`, `cmd_redacted`
//!   (bool), `exit_code`, `head`, `dirty`, `os`, `recorded_at`, `author`,
//!   `confinement`, `tdd_task` (absent in the ledger -> JSON null).

mod common;
mod deliver_support;

use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::process::Output;
use std::time::{SystemTime, UNIX_EPOCH};

use common::{code, show, stderr, Engagement, TempPlace, TempRepo};
use deliver_support::*;
use serde_json::{json, Value};

const SECRET_CMD: &str = "tool --token sekretvalue1 --verbose";
const SECRET_REDACTED: &str = "tool --token [REDACTED] --verbose";

fn spec() -> String {
    spec_text(&[("R1", "one", &["a"]), ("R2", "two", &["b"])])
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn no_clap_error(o: &Output) {
    let e = stderr(o);
    assert!(
        !e.contains("unrecognized subcommand") && !e.contains("unexpected argument"),
        "clap usage error, not a domain result: {}",
        show(o)
    );
}

fn export(fx: &Fx, out: &Path) -> Output {
    fx.fde(&["evidence", "export", "--out", out.to_str().unwrap()])
}

/// Patch every ledger record to the schema-4 shape.
fn to_schema4(fx: &Fx, patch: impl Fn(usize, &mut Value)) {
    let mut l = fx.read_ledger();
    l["schema"] = json!(4);
    for (i, r) in l["records"].as_array_mut().unwrap().iter_mut().enumerate() {
        r["os"] = json!("macos");
        r["recorded_at"] = json!(1_700_000_000 + i as u64);
        patch(i, r);
    }
    fx.write_ledger(&l);
}

/// Ratified target with a counted ledger: [0] RED R1 (plain, author+conf),
/// [1] GREEN R1 (tdd_task), [2] RED R2 (secret cmd), [3] PASS R2 (home path).
fn seeded() -> (Fx, String) {
    let fx = Fx::human(&spec());
    let home_cmd = format!(
        "cat {}/notes.txt",
        std::env::var("HOME").unwrap_or("/root".into())
    );
    fx.append(&[
        red("R1", "cmd-r1-red").conf("outside"),
        green("R1", "cmd-r1-green").dirty(),
        red("R2", SECRET_CMD),
        pass("R2", &home_cmd),
    ]);
    to_schema4(&fx, |i, r| {
        if i == 0 {
            r["author"] = json!("alice");
        }
        if i == 1 {
            r["tdd_task"] = json!("task-7");
        }
    });
    (fx, home_cmd)
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
}

/// exit 1, no clap error, and `file` still does not exist.
fn assert_refused_nothing_written(o: &Output, file: &Path, what: &str) {
    no_clap_error(o);
    assert_eq!(code(o), Some(1), "{what}: exit 1: {}", show(o));
    assert!(
        fs::symlink_metadata(file).is_err(),
        "{what}: nothing may be written at {}",
        file.display()
    );
}

// ------------------------------------------------------------ success shape

#[test]
fn r2_export_writes_header_and_records_with_exit_0() {
    let (fx, _) = seeded();
    let od = out_dir();
    let f = od.path.join("ev.json");
    let before = now();
    let o = export(&fx, &f);
    let after = now();
    no_clap_error(&o);
    assert_eq!(code(&o), Some(0), "export: {}", show(&o));
    let j = read_json(&f);
    let rat = fx.ratification();
    assert!(j["schema"].is_u64(), "schema: {j}");
    assert_eq!(j["spec_fingerprint"], rat["fingerprint"], "fingerprint");
    assert_eq!(j["ratified_head"], rat["head"], "ratified_head");
    assert_eq!(j["os"], std::env::consts::OS, "source os");
    assert!(
        j["hostname"].as_str().is_some_and(|h| !h.is_empty()),
        "hostname: {j}"
    );
    assert_eq!(j["fde_version"], env!("CARGO_PKG_VERSION"), "fde version");
    let t = j["exported_at"].as_u64().expect("exported_at unix seconds");
    assert!(
        before <= t && t <= after + 1,
        "exported_at {t} not in [{before},{after}]"
    );
    let recs = j["records"].as_array().expect("records array");
    assert_eq!(recs.len(), 4, "all four counted records: {j}");
    for r in recs {
        for k in [
            "req",
            "kind",
            "cmd",
            "cmd_redacted",
            "exit_code",
            "head",
            "dirty",
            "os",
            "recorded_at",
            "author",
            "confinement",
            "tdd_task",
        ] {
            assert!(r.get(k).is_some(), "record lacks key {k}: {r}");
        }
        assert!(
            r.get("fingerprint").is_none(),
            "no per-record fingerprint: {r}"
        );
    }
    assert_eq!(recs[0]["req"], "R1");
    assert_eq!(recs[0]["kind"], "red");
    assert_eq!(recs[0]["cmd"], "cmd-r1-red");
    assert_eq!(recs[0]["cmd_redacted"], false);
    assert_eq!(recs[0]["exit_code"], 1);
    assert_eq!(recs[0]["head"], fx.head());
    assert_eq!(recs[0]["dirty"], false);
    assert_eq!(
        recs[0]["os"], "macos",
        "record os is the recording machine's"
    );
    assert_eq!(recs[0]["recorded_at"], 1_700_000_000u64);
    assert_eq!(recs[0]["author"], "alice");
    assert_eq!(recs[0]["confinement"], "outside");
    assert!(recs[0]["tdd_task"].is_null());
    assert_eq!(recs[1]["kind"], "green");
    assert_eq!(recs[1]["exit_code"], 0);
    assert_eq!(recs[1]["dirty"], true);
    assert_eq!(recs[1]["tdd_task"], "task-7");
    assert!(recs[1]["author"].is_null() && recs[1]["confinement"].is_null());
    assert_eq!(recs[3]["kind"], "pass");
}

#[test]
fn r2_export_accepts_an_explicit_target_from_another_cwd() {
    let (fx, _) = seeded();
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = fx.run(
        &od.path,
        &[
            "evidence",
            "export",
            "--out",
            f.to_str().unwrap(),
            fx.root.to_str().unwrap(),
        ],
        &[],
    );
    no_clap_error(&o);
    assert_eq!(code(&o), Some(0), "export TARGET: {}", show(&o));
    assert_eq!(read_json(&f)["records"].as_array().unwrap().len(), 4);
}

#[test]
fn r2_export_does_not_modify_the_ledger() {
    let (fx, _) = seeded();
    let before = fs::read(fx.ledger_path()).unwrap();
    let od = out_dir();
    let o = export(&fx, &od.path.join("ev.json"));
    no_clap_error(&o);
    assert_eq!(code(&o), Some(0), "premise: export: {}", show(&o));
    assert_eq!(fs::read(fx.ledger_path()).unwrap(), before, "ledger bytes");
}

// ------------------------------------------------------------ refusals: target

#[test]
fn r2_export_refuses_a_registered_but_unratified_target() {
    let e = Engagement::new(&[("R1", "x")]);
    e.begin();
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = e.fde(&["evidence", "export", "--out", f.to_str().unwrap()]);
    assert_refused_nothing_written(&o, &f, "unratified");
}

#[test]
fn r2_export_refuses_an_unregistered_target() {
    let repo = TempRepo::new();
    let state = TempPlace::new("fde-state-");
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = common::run_fde(
        &repo.root,
        &state.path,
        &["evidence", "export", "--out", f.to_str().unwrap()],
    );
    assert_refused_nothing_written(&o, &f, "unregistered");
}

#[test]
fn r2_export_refuses_when_no_record_is_counted() {
    let fx = Fx::human(&spec());
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = export(&fx, &f);
    assert_refused_nothing_written(&o, &f, "empty ledger");
}

/// Re-ratify with a changed R1: R2's old RED is carried over, R1's is stale.
fn reratify_changing_r1(fx: &Fx) {
    let s = spec_text(&[("R1", "one changed", &["a"]), ("R2", "two", &["b"])]);
    fs::write(&fx.spec, s).unwrap();
    let o = fx.fde(&["ratify", "--spec", fx.spec.to_str().unwrap()]);
    assert_eq!(code(&o), Some(0), "premise: re-ratify: {}", show(&o));
}

#[test]
fn r2_export_refuses_when_only_a_carried_red_remains() {
    let fx = Fx::human(&spec());
    fx.append(&[red("R2", "cmd-r2-old-red")]);
    to_schema4(&fx, |_, _| {});
    reratify_changing_r1(&fx);
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = export(&fx, &f);
    assert_refused_nothing_written(&o, &f, "only carried RED (0 counted)");
}

#[test]
fn r2_export_omits_a_carried_red_but_keeps_current_epoch_records() {
    let fx = Fx::human(&spec());
    fx.append(&[red("R2", "cmd-r2-old-red")]);
    to_schema4(&fx, |_, _| {});
    reratify_changing_r1(&fx);
    fx.append(&[red("R1", "cmd-r1-new-red")]);
    let mut l = fx.read_ledger();
    l["records"][1]["os"] = json!("macos");
    l["records"][1]["recorded_at"] = json!(1_700_000_100u64);
    fx.write_ledger(&l);
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = export(&fx, &f);
    no_clap_error(&o);
    assert_eq!(code(&o), Some(0), "export: {}", show(&o));
    let j = read_json(&f);
    let cmds: Vec<&str> = j["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cmd"].as_str().unwrap())
        .collect();
    assert_eq!(
        cmds,
        vec!["cmd-r1-new-red"],
        "carried RED must not be exported"
    );
    assert_eq!(j["spec_fingerprint"], fx.ratification()["fingerprint"]);
}

// ------------------------------------------------------------ refusals: FILE

#[test]
fn r2_export_refuses_an_existing_file_and_leaves_it_untouched() {
    let (fx, _) = seeded();
    let od = out_dir();
    let f = od.path.join("ev.json");
    fs::write(&f, b"precious").unwrap();
    let o = export(&fx, &f);
    no_clap_error(&o);
    assert_eq!(code(&o), Some(1), "existing: {}", show(&o));
    assert_eq!(fs::read(&f).unwrap(), b"precious");
}

#[test]
fn r2_export_refuses_a_broken_symlink_and_does_not_create_its_target() {
    let (fx, _) = seeded();
    let od = out_dir();
    let f = od.path.join("ev.json");
    let dangling = od.path.join("dangling-target.json");
    symlink(&dangling, &f).unwrap();
    let o = export(&fx, &f);
    no_clap_error(&o);
    assert_eq!(code(&o), Some(1), "broken symlink: {}", show(&o));
    assert!(fs::symlink_metadata(&f).unwrap().file_type().is_symlink());
    assert!(
        fs::symlink_metadata(&dangling).is_err(),
        "link target created"
    );
}

#[test]
fn r2_export_refuses_a_file_inside_the_target() {
    let (fx, _) = seeded();
    let f = fx.root.join("ev.json");
    let o = export(&fx, &f);
    assert_refused_nothing_written(&o, &f, "inside target");
}

#[test]
fn r2_export_refuses_a_file_in_a_target_subdir_via_a_symlinked_parent() {
    // The target/state-dir test canonicalizes the parent first.
    let (fx, _) = seeded();
    let od = out_dir();
    fs::create_dir_all(fx.root.join("sub")).unwrap();
    let link = od.path.join("via-link");
    symlink(fx.root.join("sub"), &link).unwrap();
    let o = export(&fx, &link.join("ev.json"));
    no_clap_error(&o);
    assert_eq!(
        code(&o),
        Some(1),
        "symlinked parent into target: {}",
        show(&o)
    );
    assert!(
        !fx.root.join("sub").join("ev.json").exists(),
        "written into target"
    );
}

#[test]
fn r2_export_refuses_a_file_inside_the_state_dir() {
    let (fx, _) = seeded();
    let f = fx.state.join("ev.json");
    let o = export(&fx, &f);
    assert_refused_nothing_written(&o, &f, "inside state dir");
}

#[test]
fn r2_export_refuses_a_file_in_the_state_dir_via_a_symlinked_parent() {
    let (fx, _) = seeded();
    let od = out_dir();
    let link = od.path.join("via-state");
    symlink(&fx.state, &link).unwrap();
    let o = export(&fx, &link.join("ev.json"));
    no_clap_error(&o);
    assert_eq!(
        code(&o),
        Some(1),
        "symlinked parent into state dir: {}",
        show(&o)
    );
    assert!(!fx.state.join("ev.json").exists(), "written into state dir");
}

#[test]
fn r2_export_refuses_when_the_parent_directory_is_missing() {
    let (fx, _) = seeded();
    let od = out_dir();
    let f = od.path.join("no-such-dir").join("ev.json");
    let o = export(&fx, &f);
    assert_refused_nothing_written(&o, &f, "missing parent");
    assert!(
        !od.path.join("no-such-dir").exists(),
        "parent must not be created"
    );
}

// ------------------------------------------------------------ redaction

#[test]
fn r2_export_redacts_only_the_secret_argument_and_flags_it() {
    let (fx, home_cmd) = seeded();
    let od = out_dir();
    let f = od.path.join("ev.json");
    let o = export(&fx, &f);
    no_clap_error(&o);
    assert_eq!(code(&o), Some(0), "export: {}", show(&o));
    let raw = fs::read_to_string(&f).unwrap();
    assert!(!raw.contains("sekretvalue1"), "secret leaked: {raw}");
    let j: Value = serde_json::from_str(&raw).unwrap();
    let r = j["records"].as_array().unwrap();
    assert_eq!(r[2]["cmd"], SECRET_REDACTED);
    assert_eq!(r[2]["cmd_redacted"], true);
    // untouched records: verbatim cmd, cmd_redacted false
    assert_eq!(r[0]["cmd"], "cmd-r1-red");
    assert_eq!(r[0]["cmd_redacted"], false);
    // path replacement (deliver's home -> ~) is NOT applied to the export
    assert_eq!(r[3]["cmd"], home_cmd.as_str(), "paths must stay verbatim");
    assert_eq!(
        r[3]["cmd_redacted"], false,
        "a path-only change is not a redaction"
    );
}
