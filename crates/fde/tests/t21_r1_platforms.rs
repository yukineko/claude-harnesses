// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t21 R1: a requirement may declare `platforms = ["linux" | "macos", ...]`.
//!
//! Written by an independent test author (CLAUDE.md §2(a)); the implementer
//! must not edit these tests to pass.
//!
//! The machine under test is Linux, so `macos` is the foreign OS and `linux`
//! the native one. Tests that depend on that are ignored (with a reason) on
//! any other OS; they are not silently turned into passes.
//!
//! Not covered here (cannot be driven from a test on Linux/macOS): "the
//! current OS is neither linux nor macos / undeterminable, so every
//! requirement with `platforms` is not runnable" (the build target's OS cannot
//! be changed from a test).

mod common;

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use common::{
    changed_files, code, fde_bin, git, parse_resolved, show, snapshot_files, stderr, stdout,
    Engagement, TempPlace, TEST_SESSION_ID,
};
use serde_json::{json, Value};

const SECTION: &str = "not runnable here (environment)";

/// A spec whose requirements each carry an optional raw TOML `platforms` value.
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

/// A ratified engagement over `reqs` (id, raw platforms value).
fn ratified(reqs: &[(&str, Option<&str>)]) -> Engagement {
    let e = Engagement::new(&[("R1", "placeholder")]);
    fs::write(&e.spec, spec_text(reqs)).unwrap();
    e.begin();
    e.ratify();
    e
}

fn ev(e: &Engagement, kind: &str, req: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", cmd])
}

fn verify(e: &Engagement) -> Output {
    e.fde(&["evidence", "verify"])
}

fn report(e: &Engagement) -> Output {
    e.fde(&["report"])
}

fn both(out: &Output) -> String {
    format!("{}\n{}", stdout(out), stderr(out))
}

fn target_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

/// Write records for `req` straight into the ledger (what a run on another
/// machine would have left), in the shape the real `fde evidence` writes.
fn seed(e: &Engagement, req: &str, kinds: &[(&str, i32)]) {
    let dir = target_dir(e);
    let ledger_path = dir.join("evidence.json");
    let mut l: Value = match fs::read(&ledger_path) {
        Ok(b) => serde_json::from_slice(&b).unwrap(),
        Err(_) => json!({"schema": 4, "records": []}),
    };
    let rat: Value =
        serde_json::from_slice(&fs::read(dir.join("ratification.json")).unwrap()).unwrap();
    let head = git(e.root(), &["rev-parse", "HEAD"]).trim().to_string();
    let dirty = !git(
        e.root(),
        &[
            "status",
            "--porcelain",
            "--untracked-files=normal",
            "--ignored=no",
        ],
    )
    .trim()
    .is_empty();
    for (kind, exit_code) in kinds {
        l["records"].as_array_mut().unwrap().push(json!({
            "fingerprint": rat["fingerprint"].as_str().unwrap(),
            "req": req, "kind": kind, "cmd": format!("test -f flag-{req}"),
            "exit_code": exit_code,
            "head": head,
            "dirty": dirty,
            "ratified_head": rat["head"].as_str().unwrap(),
            "confinement": "undetected",
            "os": "macos",
            "recorded_at": 1_700_000_000u64,
        }));
    }
    fs::create_dir_all(&dir).unwrap();
    fs::write(&ledger_path, serde_json::to_vec_pretty(&l).unwrap()).unwrap();
}

/// Lines of `text` that start a unresolved/unmeasured section.
fn section_lines<'a>(text: &'a str, prefix: &str) -> Vec<&'a str> {
    text.lines()
        .map(str::trim_start)
        .filter(|l| l.starts_with(prefix))
        .collect()
}

/// The `not runnable here (environment)` section of `text`: the line that
/// contains the title plus the indented lines that follow it. Empty when the
/// title is absent.
fn not_runnable_section(text: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for l in text.lines() {
        if l.contains(SECTION) {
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

/// Whether `req` is listed as unmeasured (no evidence): `fde report` prints an
/// `unmeasured (...)` line, `fde evidence verify` prints `<ID> (no evidence)`.
fn listed_unmeasured(text: &str, req: &str) -> bool {
    section_lines(text, "unmeasured (")
        .iter()
        .any(|l| l.contains(req))
        || text.contains(&format!("{req} (no evidence)"))
}

/// Control for the tests below: a requirement without `platforms` is listed
/// as unmeasured today, so "R1 is not listed as unmeasured" is a real
/// observation and not an artefact of a format this test cannot read.
fn assert_unmeasured_lists(text: &str, req: &str) {
    assert!(
        listed_unmeasured(text, req),
        "control: {req} (no platforms, no evidence) must be listed as unmeasured: {text}"
    );
}

// ---------------------------------------------------------------------------
// refusal: a foreign-OS requirement's evidence is not run, not recorded
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "uses Linux as the foreign-OS fixture"
)]
fn macos_requirement_evidence_is_refused_without_running_or_recording() {
    let e = ratified(&[("R1", Some("[\"macos\"]")), ("R2", None)]);
    for kind in ["red", "green", "pass"] {
        let marker = format!("ran-{kind}");
        let cmd = format!("touch {marker}; false");
        let before = snapshot_files(&e.state.path);
        let out = ev(&e, kind, "R1", &cmd);
        assert_eq!(code(&out), Some(2), "{kind}: exit 2: {}", show(&out));
        assert!(
            stderr(&out).starts_with("fde: env-mismatch:"),
            "{kind}: stderr must start with `fde: env-mismatch:`: {}",
            show(&out)
        );
        assert!(
            !e.root().join(&marker).exists(),
            "{kind}: CMD must not have been run (marker file exists)"
        );
        let after = snapshot_files(&e.state.path);
        assert!(
            changed_files(&e.state.path, &before, &after).is_empty(),
            "{kind}: nothing may be recorded"
        );
    }
    // Control: the same command for a requirement without `platforms` does
    // run (marker appears), so the absence above comes from the refusal.
    let out = ev(&e, "red", "R2", "touch ran-control; false");
    assert_eq!(code(&out), Some(0), "control RED R2: {}", show(&out));
    assert!(
        e.root().join("ran-control").exists(),
        "control: CMD for R2 must have run"
    );
}

// ---------------------------------------------------------------------------
// report / verify: the `not runnable here (environment)` section
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "uses Linux as the foreign-OS fixture"
)]
fn no_evidence_macos_requirement_is_not_runnable_not_unmeasured() {
    let e = ratified(&[("R1", Some("[\"macos\"]")), ("R2", None)]);
    for (name, out) in [("report", report(&e)), ("verify", verify(&e))] {
        assert_eq!(code(&out), Some(1), "{name}: exit 1: {}", show(&out));
        let text = both(&out);
        let sec = not_runnable_section(&text);
        assert!(
            sec.contains("R1") && sec.contains("macos"),
            "{name}: the `{SECTION}` section must name R1 and macos: {text}"
        );
        assert!(
            !sec.contains("R2"),
            "{name}: R2 (no platforms) must not be in the not-runnable section: {text}"
        );
        assert_unmeasured_lists(&text, "R2");
        assert!(
            !listed_unmeasured(&text, "R1"),
            "{name}: R1 must not be listed as unmeasured: {text}"
        );
    }
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "uses Linux as the foreign-OS fixture"
)]
fn red_then_green_macos_requirement_counts_as_complete_on_linux() {
    let e = ratified(&[("R1", Some("[\"macos\"]"))]);
    seed(&e, "R1", &[("red", 1), ("green", 0)]);
    let v = verify(&e);
    assert_eq!(code(&v), Some(0), "verify: complete: {}", show(&v));
    let r = report(&e);
    assert_eq!(code(&r), Some(0), "report: complete: {}", show(&r));
    for out in [&v, &r] {
        assert!(
            not_runnable_section(&both(out)).is_empty(),
            "a RED->GREEN requirement is not `{SECTION}`: {}",
            show(out)
        );
    }
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "uses Linux as the foreign-OS fixture"
)]
fn pass_only_macos_requirement_stays_pass_only_and_incomplete() {
    let e = ratified(&[("R1", Some("[\"macos\"]"))]);
    seed(&e, "R1", &[("pass", 0)]);
    for (name, out) in [("report", report(&e)), ("verify", verify(&e))] {
        assert_eq!(code(&out), Some(1), "{name}: exit 1: {}", show(&out));
        let text = both(&out);
        assert!(
            text.contains("PASS") && text.contains("R1"),
            "{name}: R1 must be named as PASS-only: {text}"
        );
        assert!(
            !not_runnable_section(&text).contains("R1"),
            "{name}: a PASS-only requirement keeps its PASS-only treatment, not the not-runnable section: {text}"
        );
    }
}

// ---------------------------------------------------------------------------
// native OS and no-platforms are unchanged
// ---------------------------------------------------------------------------

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "uses Linux as the native-OS fixture"
)]
fn linux_requirement_records_red_green_as_before_and_schema_is_4() {
    let e = ratified(&[("R1", Some("[\"linux\"]"))]);
    let cmd = "test -f flag-R1";
    assert_eq!(code(&ev(&e, "red", "R1", cmd)), Some(0), "RED R1");
    fs::write(e.root().join("flag-R1"), "").unwrap();
    assert_eq!(code(&ev(&e, "green", "R1", cmd)), Some(0), "GREEN R1");
    let v = verify(&e);
    assert_eq!(code(&v), Some(0), "verify: {}", show(&v));
    let r = report(&e);
    assert_eq!(code(&r), Some(0), "report: {}", show(&r));
    let l: Value =
        serde_json::from_slice(&fs::read(target_dir(&e).join("evidence.json")).unwrap()).unwrap();
    assert_eq!(
        l["schema"], 4,
        "evidence.json schema is 4 since fde-t22 R1: {l}"
    );
}

#[test]
fn requirement_without_platforms_has_no_not_runnable_section() {
    let e = ratified(&[("R1", None)]);
    for (name, out) in [("report", report(&e)), ("verify", verify(&e))] {
        assert_eq!(code(&out), Some(1), "{name}: exit 1: {}", show(&out));
        let text = both(&out);
        assert!(
            !text.contains("not runnable here"),
            "{name}: no platforms means no new section: {text}"
        );
        assert_unmeasured_lists(&text, "R1");
    }
}

// ---------------------------------------------------------------------------
// `fde begin` rejects an invalid `platforms`
// ---------------------------------------------------------------------------

#[test]
fn begin_rejects_invalid_platforms_with_exit_2_and_registers_nothing() {
    // Control: a valid declaration (both OSes) registers.
    let ok = Engagement::new(&[("R1", "x")]);
    fs::write(
        &ok.spec,
        spec_text(&[("R1", Some("[\"linux\", \"macos\"]"))]),
    )
    .unwrap();
    let out = ok.fde(&["begin", "--spec", ok.spec_str()]);
    assert_eq!(
        code(&out),
        Some(0),
        "control: valid platforms: {}",
        show(&out)
    );

    for bad in [
        "[]",
        "[\"windows\"]",
        "[\"linux\", \"plan9\"]",
        "\"macos\"",
        "[1]",
        "[[\"macos\"]]",
        "true",
    ] {
        let e = Engagement::new(&[("R1", "x")]);
        fs::write(&e.spec, spec_text(&[("R1", Some(bad))])).unwrap();
        let before = snapshot_files(&e.state.path);
        let out = e.fde(&["begin", "--spec", e.spec_str()]);
        assert_eq!(
            code(&out),
            Some(2),
            "platforms = {bad}: begin must exit 2: {}",
            show(&out)
        );
        assert!(
            !stderr(&out).trim().is_empty(),
            "platforms = {bad}: a reason on stderr: {}",
            show(&out)
        );
        let after = snapshot_files(&e.state.path);
        assert!(
            changed_files(&e.state.path, &before, &after).is_empty(),
            "platforms = {bad}: nothing may be registered"
        );
    }
}

// ---------------------------------------------------------------------------
// stop-gate
// ---------------------------------------------------------------------------

fn stop_gate(state: &std::path::Path) -> Output {
    let elsewhere = TempPlace::new("fde-stopgate-cwd-");
    let payload = json!({
        "session_id": TEST_SESSION_ID,
        "stop_hook_active": false,
        "transcript_path": "/dev/null",
        "hook_event_name": "Stop",
    });
    let mut c = Command::new(fde_bin());
    c.current_dir(&elsewhere.path)
        .arg("stop-gate")
        .env("FDE_STATE_DIR", state)
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().expect("spawn stop-gate");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    child.wait_with_output().expect("wait stop-gate")
}

#[test]
#[cfg_attr(
    not(target_os = "linux"),
    ignore = "uses Linux as the foreign-OS fixture"
)]
fn stop_gate_block_reason_has_a_not_runnable_line_with_the_requirement_id() {
    let e = ratified(&[("R1", Some("[\"macos\"]"))]);
    let out = stop_gate(&e.state.path);
    assert_eq!(code(&out), Some(0), "stop-gate exits 0: {}", show(&out));
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("stdout must be one JSON value ({err}): {}", show(&out)));
    assert_eq!(v["decision"], "block", "decision: {}", show(&out));
    let reason = v["reason"].as_str().expect("reason string");
    assert!(
        reason
            .lines()
            .any(|l| l.contains("not runnable here (") && l.contains("R1")),
        "reason needs a `not runnable here (` line naming R1: {reason}"
    );
}

// ---------------------------------------------------------------------------
// classify
// ---------------------------------------------------------------------------

#[test]
fn classify_maps_env_mismatch_to_run_elsewhere() {
    let e = ratified(&[("R1", None)]);
    let file = e.spec_dir.path.join("out.txt");
    fs::write(
        &file,
        "fde: env-mismatch: R1 declares platforms [macos], this machine is linux\n",
    )
    .unwrap();
    let out = e.fde(&[
        "run",
        "classify",
        "--req",
        "R1",
        "--exit-code",
        "2",
        "--output-file",
        file.to_str().unwrap(),
    ]);
    assert_eq!(code(&out), Some(0), "classify exits 0: {}", show(&out));
    let v: Value = serde_json::from_str(stdout(&out).trim())
        .unwrap_or_else(|err| panic!("classify must print JSON ({err}): {}", show(&out)));
    assert_eq!(v["class"], "env-mismatch", "{v}");
    assert_eq!(v["action"], "run-elsewhere", "{v}");
}
