// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-a3 (A3 regression baseline): `fde baseline --cmd CMD` records the passing
//! libtest names of a ratified target; `fde report` re-runs CMD and reports
//! "回帰ベースライン: 未設定 / 未実行 / stale / 退行 / 退行なし (N 件比較)".
//!
//! Spec (ratified): ~/.local/share/fde-specs/fde-a3/specs/fde-a3.toml
//! (R1, R2, R3, A1..A14). Written by the test author only (CLAUDE.md 2(a));
//! the implementer must not edit these tests.
//! Run: `cargo test -p fde --test backlog_20261214_baseline_regression`.
//!
//! Contract the tests pin that the spec leaves open (see the author's report):
//!
//! * the baseline record is a file named `baseline.json` somewhere under the
//!   state dir (A3 says "例: `baseline.json`"); it is JSON, holds the pass set
//!   and the FAILED set as arrays of strings, the CMD string, the CMD exit
//!   status and the ratified HEAD;
//! * the report prints the literal lines of R2/R3 (see each test);
//! * rerun CMDs print a libtest `test result: ... N passed; M failed; K ignored`
//!   line (A13/R2 count cross-check), so a rerun CMD without one is
//!   undeterminable. Baseline CMDs in R1 acceptance 1/2 do not need one.
//!
//! Environment dependence (ruling 2026-12-14): the evidence executor needs a
//! working confinement (bwrap on Linux). If its preflight fails, every test
//! panics with a message starting "environment:" so the environment cannot be
//! mistaken for a missing feature.

mod common;
mod deliver_support;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::OnceLock;

use common::{
    code, git, pretooluse_payload, run_gate, show, snapshot_files, stderr, stdout, Engagement,
    TempPlace,
};
use deliver_support::{std_spec, FakeOverwatch, Fx, OwMode};
use serde_json::{json, Value};

// ----------------------------- helpers -------------------------------------

fn text(o: &Output) -> String {
    format!("{}\n{}", stdout(o), stderr(o))
}

/// A real domain result, not a clap usage error (the feature is missing when
/// `fde baseline` is an unknown subcommand).
fn assert_domain(o: &Output, what: &str) {
    let e = stderr(o);
    assert!(
        !e.contains("unrecognized subcommand") && !e.contains("unexpected argument"),
        "{what}: clap usage error, not a domain result: {}",
        show(o)
    );
}

fn looks_environmental(t: &str) -> bool {
    let l = t.to_lowercase();
    l.contains("bwrap") || l.contains("preflight") || l.contains("sandbox-exec")
}

/// Probe once whether the confinement works at all. Panics "environment: ..."
/// (never skips) when it does not.
fn confinement_guard() {
    static PROBE: OnceLock<Option<String>> = OnceLock::new();
    let r = PROBE.get_or_init(|| {
        let e = Engagement::ratified(&[("R1", "probe")]);
        let o = e.fde(&["evidence", "red", "--req", "R1", "--cmd", "false"]);
        let t = text(&o);
        if code(&o) != Some(0) && looks_environmental(&t) {
            Some(t)
        } else {
            None
        }
    });
    if let Some(t) = r {
        panic!("environment: evidence confinement preflight failed (not a feature gap): {t}");
    }
}

fn ratified() -> Engagement {
    confinement_guard();
    Engagement::ratified(&[("R1", "first")])
}

fn env_panic_if_needed(o: &Output, what: &str) {
    if code(o) != Some(0) && looks_environmental(&text(o)) {
        panic!("environment: {what}: {}", show(o));
    }
}

fn baseline(e: &Engagement, cmd: &str) -> Output {
    e.fde(&["baseline", "--cmd", cmd])
}

/// All `baseline.json` files in the state dir: (path, text).
fn records(e: &Engagement) -> Vec<(PathBuf, String)> {
    snapshot_files(&e.state.path)
        .into_iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n == "baseline.json"))
        .map(|(p, b)| (p, String::from_utf8_lossy(&b).into_owned()))
        .collect()
}

fn head(e: &Engagement) -> String {
    git(e.root(), &["rev-parse", "HEAD"]).trim().to_owned()
}

fn commit_empty(e: &Engagement) {
    git(
        e.root(),
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "advance",
        ],
    );
}

fn flag_path(e: &Engagement, name: &str) -> PathBuf {
    e.spec_dir.path.join(name)
}

/// Shell snippet printing libtest lines for `(name, status)` pairs followed by
/// a consistent `test result:` line.
fn lines(entries: &[(&str, &str)]) -> String {
    let n = |s: &str| entries.iter().filter(|(_, st)| *st == s).count();
    let mut v: Vec<String> = entries
        .iter()
        .map(|(name, st)| format!("echo 'test {name} ... {st}'"))
        .collect();
    v.push(format!(
        "echo 'test result: {}. {} passed; {} failed; {} ignored; 0 measured; 0 filtered out'",
        if n("FAILED") == 0 { "ok" } else { "FAILED" },
        n("ok"),
        n("FAILED"),
        n("ignored")
    ));
    v.join("; ")
}

/// a::x always ok; a::y ok unless `flag` exists, then FAILED (exit 101).
fn cmd_y_fails_when(flag: &Path) -> String {
    format!(
        "if [ -f {f} ]; then {bad}; exit 101; else {good}; fi",
        f = flag.display(),
        bad = lines(&[("a::x", "ok"), ("a::y", "FAILED")]),
        good = lines(&[("a::x", "ok"), ("a::y", "ok")])
    )
}

/// a::x always ok; a::y vanishes when `flag` exists.
fn cmd_y_vanishes_when(flag: &Path) -> String {
    format!(
        "if [ -f {f} ]; then {gone}; else {good}; fi",
        f = flag.display(),
        gone = lines(&[("a::x", "ok")]),
        good = lines(&[("a::x", "ok"), ("a::y", "ok")])
    )
}

/// Normal output (x, y ok) unless `flag` exists, then `other`.
fn cmd_normal_unless(flag: &Path, other: &str) -> String {
    format!(
        "if [ -f {f} ]; then {other}; else {good}; fi",
        f = flag.display(),
        good = lines(&[("a::x", "ok"), ("a::y", "ok")])
    )
}

fn red_then_green(e: &Engagement) {
    let flag = flag_path(e, "ev-flag");
    let cmd = format!("test -f {}", flag.display());
    let r = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    env_panic_if_needed(&r, "setup RED");
    assert_eq!(code(&r), Some(0), "setup RED: {}", show(&r));
    fs::write(&flag, "").unwrap();
    let g = e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd]);
    env_panic_if_needed(&g, "setup GREEN");
    assert_eq!(code(&g), Some(0), "setup GREEN: {}", show(&g));
}

/// Ratified, all requirements RED->GREEN, baseline recorded from `cmd_for`.
fn clean_with_baseline(cmd_for: impl FnOnce(&Engagement) -> String) -> Engagement {
    let e = ratified();
    red_then_green(&e);
    let cmd = cmd_for(&e);
    let b = baseline(&e, &cmd);
    assert_domain(&b, "baseline setup");
    env_panic_if_needed(&b, "setup baseline");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
    assert_eq!(records(&e).len(), 1, "one record: {}", show(&b));
    e
}

/// The record's string arrays as sets (pass set / FAILED set live in these).
fn string_arrays(v: &Value, out: &mut Vec<BTreeSet<String>>) {
    match v {
        Value::Array(a) => {
            if !a.is_empty() && a.iter().all(Value::is_string) {
                out.push(a.iter().map(|x| x.as_str().unwrap().to_owned()).collect());
            }
            a.iter().for_each(|x| string_arrays(x, out));
        }
        Value::Object(m) => m.values().for_each(|x| string_arrays(x, out)),
        _ => {}
    }
}

fn set(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|s| (*s).to_owned()).collect()
}

fn assert_refused_nothing_written(e: &Engagement, o: &Output, what: &str) {
    assert_domain(o, what);
    assert_ne!(code(o), Some(0), "{what}: must be non-zero: {}", show(o));
    assert!(records(e).is_empty(), "{what}: nothing may be written");
}

fn re_ratify(e: &Engagement) {
    let o = e.fde(&["ratify", "--spec", e.spec_str()]);
    assert_eq!(code(&o), Some(0), "setup re-ratify: {}", show(&o));
}

// ------------------------------- R1 ----------------------------------------

#[test]
fn r1_baseline_records_pass_set_status_head_and_cmd() {
    let e = ratified();
    let h = head(&e);
    let cmd = "echo 'test a::x ... ok'; echo 'test a::y ... ok'";
    let o = baseline(&e, cmd);
    assert_domain(&o, "R1 ok");
    env_panic_if_needed(&o, "baseline");
    assert_eq!(code(&o), Some(0), "{}", show(&o));
    let recs = records(&e);
    assert_eq!(recs.len(), 1, "exactly one baseline.json: {}", show(&o));
    let t = &recs[0].1;
    for want in [&h, cmd] {
        assert!(t.contains(want), "record lacks {want:?}: {t}");
    }
    let v: Value = serde_json::from_str(t).expect("record is JSON");
    let mut arrays = Vec::new();
    string_arrays(&v, &mut arrays);
    assert!(
        arrays.contains(&set(&["a::x", "a::y"])),
        "pass set {{a::x,a::y}} missing: {t}"
    );
    assert!(
        v.to_string().contains('0'),
        "record carries exit status 0: {t}"
    );
}

#[test]
fn r1_baseline_drops_failed_keeps_failed_set_and_real_nonzero_status() {
    let e = ratified();
    let cmd = "echo 'test a::x ... ok'; echo 'test a::z ... FAILED'; exit 101";
    let o = baseline(&e, cmd);
    assert_domain(&o, "R1 failed");
    env_panic_if_needed(&o, "baseline");
    assert_eq!(code(&o), Some(0), "{}", show(&o));
    let recs = records(&e);
    assert_eq!(recs.len(), 1, "{}", show(&o));
    let v: Value = serde_json::from_str(&recs[0].1).expect("JSON");
    let mut arrays = Vec::new();
    string_arrays(&v, &mut arrays);
    assert!(
        arrays.contains(&set(&["a::x"])),
        "pass set is exactly {{a::x}}: {arrays:?}"
    );
    assert!(
        arrays.contains(&set(&["a::z"])),
        "FAILED set {{a::z}} is recorded separately: {arrays:?}"
    );
    assert!(
        !arrays
            .iter()
            .any(|s| s.contains("a::x") && s.contains("a::z")),
        "a::z must not share a set with a::x: {arrays:?}"
    );
    assert!(
        recs[0].1.contains("101"),
        "real exit status 101: {}",
        recs[0].1
    );
}

#[test]
fn r1_unregistered_target_is_refused() {
    confinement_guard();
    let e = Engagement::new(&[("R1", "first")]);
    let o = baseline(&e, "echo 'test a::x ... ok'");
    assert_refused_nothing_written(&e, &o, "unregistered");
}

#[test]
fn r1_registered_but_unratified_target_is_refused() {
    confinement_guard();
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    let o = baseline(&e, "echo 'test a::x ... ok'");
    assert_refused_nothing_written(&e, &o, "unratified");
}

#[test]
fn r1_after_spec_change_refused_and_existing_record_unchanged() {
    let e = ratified();
    let ok = baseline(&e, "echo 'test a::x ... ok'");
    assert_domain(&ok, "setup");
    assert_eq!(code(&ok), Some(0), "setup: {}", show(&ok));
    let before = records(&e);
    assert_eq!(before.len(), 1);
    let mut s = fs::read_to_string(&e.spec).unwrap();
    s.push_str("\n# changed after ratification\n");
    fs::write(&e.spec, s).unwrap();
    let o = baseline(&e, "echo 'test b::q ... ok'");
    assert_domain(&o, "spec changed");
    assert_ne!(code(&o), Some(0), "{}", show(&o));
    assert_eq!(records(&e), before, "existing record must not change");
}

#[test]
fn r1_head_advanced_past_ratified_head_refused_and_record_unchanged() {
    let e = ratified();
    let ok = baseline(&e, "echo 'test a::x ... ok'");
    assert_domain(&ok, "setup");
    assert_eq!(code(&ok), Some(0), "setup: {}", show(&ok));
    let before = records(&e);
    assert_eq!(before.len(), 1);
    commit_empty(&e);
    let o = baseline(&e, "echo 'test b::q ... ok'");
    assert_domain(&o, "head advanced");
    assert_ne!(code(&o), Some(0), "{}", show(&o));
    assert_eq!(records(&e), before, "existing record must not change");
}

#[test]
fn r1_dirty_worktree_refused_and_record_unchanged() {
    let e = ratified();
    let ok = baseline(&e, "echo 'test a::x ... ok'");
    assert_domain(&ok, "setup");
    assert_eq!(code(&ok), Some(0), "setup: {}", show(&ok));
    let before = records(&e);
    assert_eq!(before.len(), 1);
    fs::write(e.root().join("README.md"), "dirty edit\n").unwrap();
    let o = baseline(&e, "echo 'test b::q ... ok'");
    assert_domain(&o, "dirty");
    assert_ne!(code(&o), Some(0), "{}", show(&o));
    assert_eq!(records(&e), before, "existing record must not change");
}

#[test]
fn r1_unrunnable_cmds_write_nothing() {
    for cmd in ["exit 127", "exit 126", "", "   "] {
        let e = ratified();
        let o = baseline(&e, cmd);
        assert_refused_nothing_written(&e, &o, &format!("cmd {cmd:?}"));
    }
}

#[test]
fn r1_unparseable_output_writes_nothing() {
    for cmd in [
        "true",
        "echo hello",
        "echo hello; exit 1",
        "echo 'test a::x ... ignored'",
    ] {
        let e = ratified();
        let o = baseline(&e, cmd);
        assert_refused_nothing_written(&e, &o, &format!("cmd {cmd:?}"));
    }
}

#[test]
fn r1_head_moving_cmd_writes_nothing() {
    let e = ratified();
    let cmd =
        "echo 'test a::x ... ok'; git -c user.name=t -c user.email=t@t commit -q --allow-empty -m x";
    let o = baseline(&e, cmd);
    assert_refused_nothing_written(&e, &o, "head moved");
}

#[test]
fn r1_cmd_writing_outside_root_is_refused_like_evidence() {
    let e = ratified();
    let outside = flag_path(&e, "escaped-marker");
    let cmd = format!("echo 'test a::x ... ok'; touch {}", outside.display());
    // Control: evidence's executor refuses this write.
    let ev = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert!(
        !outside.exists(),
        "evidence confinement control: {}",
        show(&ev)
    );
    let o = baseline(&e, &cmd);
    assert!(
        !outside.exists(),
        "baseline wrote outside root: {}",
        show(&o)
    );
    assert_refused_nothing_written(&e, &o, "outside write");
}

#[test]
fn r1_missing_cmd_is_refused() {
    let e = ratified();
    let o = e.fde(&["baseline"]);
    assert_domain(&o, "missing --cmd");
    assert_ne!(code(&o), Some(0), "{}", show(&o));
    assert!(records(&e).is_empty());
}

#[test]
fn r1_same_name_ok_and_failed_in_baseline_cmd_writes_nothing() {
    let e = ratified();
    let o = baseline(
        &e,
        "echo 'test a::x ... ok'; echo 'test a::x ... FAILED'; echo 'test a::y ... ok'",
    );
    assert_refused_nothing_written(&e, &o, "same name ok and FAILED");
}

fn gate_decision(e: &Engagement, cmd: &str) -> Option<String> {
    let p = pretooluse_payload(
        e.root(),
        "Bash",
        json!({"command": cmd, "description": "fixture"}),
    );
    let out = run_gate(e.root(), &e.state.path, p.as_bytes());
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    v.get("hookSpecificOutput")?
        .get("permissionDecision")?
        .as_str()
        .map(str::to_string)
}

/// Regression guard (spec A7: `baseline` is not on the pre-ratification
/// allowlist). It already holds with an unknown subcommand, so it is expected
/// to pass in RED; it exists to fail if the implementer adds `baseline` to
/// `ALLOWED_FDE_SUBCOMMANDS`.
#[test]
fn r1_gate_denies_baseline_on_unratified_target() {
    confinement_guard();
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    assert_eq!(
        gate_decision(&e, "fde status").as_deref(),
        Some("allow"),
        "control: the allowlisted `fde status` is allowed"
    );
    let d = gate_decision(&e, "fde baseline --cmd 'echo test'");
    assert_ne!(d.as_deref(), Some("allow"), "baseline must not be allowed");
}

// ------------------------------- R2 ----------------------------------------

#[test]
fn r2_failed_test_is_listed_as_regression_and_exit_nonzero() {
    let e = clean_with_baseline(|e| cmd_y_fails_when(&flag_path(e, "reg")));
    fs::write(flag_path(&e, "reg"), "").unwrap();
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(t.contains("回帰ベースライン: 退行"), "{}", show(&o));
    assert!(!t.contains("回帰ベースライン: 退行なし"), "{}", show(&o));
    assert!(
        t.lines()
            .any(|l| l.contains("a::y") && l.contains("FAILED")),
        "a::y (FAILED) line: {}",
        show(&o)
    );
    // The baseline line echoes the CMD verbatim (it contains a::x and FAILED),
    // so exclude the CMD text before checking the regression listing.
    let cmd = cmd_y_fails_when(&flag_path(&e, "reg"));
    assert!(t.contains(&cmd), "CMD verbatim: {}", show(&o));
    let rest = t.replace(&cmd, "");
    assert!(
        !rest
            .lines()
            .any(|l| l.contains("a::x") && l.contains("FAILED")),
        "a::x must not be listed as FAILED: {}",
        show(&o)
    );
    assert_ne!(code(&o), Some(0), "{}", show(&o));
}

#[test]
fn r2_vanished_test_is_listed_as_disappeared() {
    let e = clean_with_baseline(|e| cmd_y_vanishes_when(&flag_path(e, "gone")));
    fs::write(flag_path(&e, "gone"), "").unwrap();
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(t.contains("回帰ベースライン: 退行"), "{}", show(&o));
    assert!(
        t.lines().any(|l| l.contains("a::y") && l.contains("消失")),
        "a::y 消失 line: {}",
        show(&o)
    );
    assert_ne!(code(&o), Some(0), "{}", show(&o));
}

#[test]
fn r2_stderr_only_failed_line_is_a_regression() {
    let e = clean_with_baseline(|e| {
        let flag = flag_path(e, "reg");
        format!(
            "if [ -f {f} ]; then echo 'test a::x ... ok'; echo 'test a::y ... FAILED' >&2; \
             echo 'test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out'; \
             else {good}; fi",
            f = flag.display(),
            good = lines(&[("a::x", "ok"), ("a::y", "ok")])
        )
    });
    fs::write(flag_path(&e, "reg"), "").unwrap();
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(t.contains("回帰ベースライン: 退行"), "{}", show(&o));
    assert!(
        t.lines()
            .any(|l| l.contains("a::y") && l.contains("FAILED")),
        "a::y (FAILED) from stderr: {}",
        show(&o)
    );
    assert_ne!(code(&o), Some(0), "{}", show(&o));
}

/// R2 acceptance 3: a regression turns a Clean report into Violation, so no
/// completion review entry (postreview) is recorded. Control: the same
/// fixture without regression records exactly one entry.
#[test]
fn r2_regression_records_no_completion_review_entry() {
    confinement_guard();
    let flag = TempPlace::new("fde-a3-flag-");
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    let cmd = cmd_y_fails_when(&flag.path.join("reg"));
    let b = fx.fde(&["baseline", "--cmd", &cmd]);
    env_panic_if_needed(&b, "setup baseline");
    assert_domain(&b, "baseline setup");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));

    let ow = FakeOverwatch::new(OwMode::Recorded);
    let c = fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())]);
    assert_eq!(code(&c), Some(0), "control report clean: {}", show(&c));
    assert_eq!(
        ow.entries("fde-deliver").len(),
        1,
        "control: clean report records one entry"
    );

    // New epoch-free fixture: the regression run.
    let flag2 = TempPlace::new("fde-a3-flag-");
    let fx2 = Fx::delegated(&std_spec());
    fx2.complete();
    let cmd2 = cmd_y_fails_when(&flag2.path.join("reg"));
    let b2 = fx2.fde(&["baseline", "--cmd", &cmd2]);
    assert_eq!(code(&b2), Some(0), "setup baseline 2: {}", show(&b2));
    fs::write(flag2.path.join("reg"), "").unwrap();
    let ow2 = FakeOverwatch::new(OwMode::Recorded);
    let r = fx2.run(&fx2.root, &["report"], &[("PATH", &ow2.path_env())]);
    assert_ne!(code(&r), Some(0), "regression is non-zero: {}", show(&r));
    assert!(text(&r).contains("回帰ベースライン: 退行"), "{}", show(&r));
    assert_eq!(
        ow2.entries("fde-deliver").len(),
        0,
        "no completion review entry on a regression"
    );
}

/// R2 acceptance (判定不能で entry が無い): an undeterminable baseline
/// verdict exits 2 and records no completion review entry.
#[test]
fn r2_undetermined_baseline_records_no_completion_review_entry() {
    confinement_guard();
    let flag = TempPlace::new("fde-a3-flag-");
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    let cmd = cmd_normal_unless(&flag.path.join("bad"), "echo hello");
    let b = fx.fde(&["baseline", "--cmd", &cmd]);
    env_panic_if_needed(&b, "setup baseline");
    assert_domain(&b, "baseline setup");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
    fs::write(flag.path.join("bad"), "").unwrap();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r = fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())]);
    assert_eq!(code(&r), Some(2), "{}", show(&r));
    assert_eq!(
        ow.entries("fde-deliver").len(),
        0,
        "no completion review entry when undeterminable"
    );
}

#[test]
fn r2_already_nonzero_report_keeps_its_exit_code() {
    // Same fixture twice: unresolved requirement (no RED/GREEN) plus a
    // baseline; one run adds a regression. The report exit must be identical.
    let mk = |regress: bool| {
        let e = ratified();
        let flag = flag_path(&e, "reg");
        let b = baseline(&e, &cmd_y_fails_when(&flag));
        assert_domain(&b, "setup baseline");
        assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
        if regress {
            fs::write(&flag, "").unwrap();
        }
        e.fde(&["report"])
    };
    let plain = mk(false);
    assert_ne!(code(&plain), Some(0), "control: {}", show(&plain));
    let with = mk(true);
    assert_domain(&with, "nonzero keeps");
    assert_eq!(code(&with), code(&plain), "{}", show(&with));
}

#[test]
fn r2_incomplete_requirements_say_not_run_and_keep_exit_code() {
    let ctl = {
        let e = ratified();
        e.fde(&["report"])
    };
    assert_ne!(code(&ctl), Some(0), "control: incomplete is non-zero");
    let e = ratified();
    let flag = flag_path(&e, "reg");
    let b = baseline(&e, &cmd_y_fails_when(&flag));
    assert_domain(&b, "setup baseline");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
    fs::write(&flag, "").unwrap();
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(
        t.contains("回帰ベースライン: 未実行 (未完了の要件あり)"),
        "{}",
        show(&o)
    );
    assert!(
        !t.contains("回帰ベースライン: 退行"),
        "CMD must not be re-run while requirements are incomplete: {}",
        show(&o)
    );
    assert_eq!(code(&o), code(&ctl), "exit code unchanged: {}", show(&o));
}

#[test]
fn r2_no_regression_reports_count_and_ignores_new_tests() {
    let e = clean_with_baseline(|e| {
        cmd_normal_unless(
            &flag_path(e, "newtest"),
            &lines(&[("a::x", "ok"), ("a::y", "ok"), ("a::new", "ok")]),
        )
    });
    fs::write(flag_path(&e, "newtest"), "").unwrap();
    let o = e.fde(&["report"]);
    assert!(
        text(&o).contains("回帰ベースライン: 退行なし (2 件比較)"),
        "{}",
        show(&o)
    );
    assert_eq!(code(&o), Some(0), "{}", show(&o));
}

#[test]
fn r2_unrunnable_rerun_is_undetermined_exit_2() {
    let e = clean_with_baseline(|e| cmd_normal_unless(&flag_path(e, "boom"), "exit 127"));
    fs::write(flag_path(&e, "boom"), "").unwrap();
    let o = e.fde(&["report"]);
    assert_domain(&o, "unrunnable rerun");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(
        !text(&o).contains("回帰ベースライン: 退行なし"),
        "{}",
        show(&o)
    );
}

#[test]
fn r2_unparseable_rerun_is_undetermined_exit_2() {
    let e = clean_with_baseline(|e| cmd_normal_unless(&flag_path(e, "noise"), "echo hello"));
    fs::write(flag_path(&e, "noise"), "").unwrap();
    let o = e.fde(&["report"]);
    assert_domain(&o, "unparseable rerun");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(
        !text(&o).contains("回帰ベースライン: 退行なし"),
        "{}",
        show(&o)
    );
}

#[test]
fn r2_rerun_cmd_nonzero_but_parseable_is_decided_by_comparison() {
    // Baseline run exits 101 with a FAILED line; the rerun is the same shape.
    let e = clean_with_baseline(|_| {
        format!("{}; exit 101", lines(&[("a::x", "ok"), ("a::z", "FAILED")]))
    });
    let o = e.fde(&["report"]);
    assert_domain(&o, "nonzero parseable rerun");
    assert!(
        text(&o).contains("回帰ベースライン: 退行なし (1 件比較)"),
        "a nonzero CMD alone is not undeterminable: {}",
        show(&o)
    );
    assert_eq!(code(&o), Some(0), "{}", show(&o));
}

#[test]
fn r2_same_name_ok_and_failed_on_rerun_is_undetermined_exit_2() {
    let e = clean_with_baseline(|e| {
        cmd_normal_unless(
            &flag_path(e, "mix"),
            "echo 'test a::x ... ok'; echo 'test a::x ... FAILED'; echo 'test a::y ... ok'; \
             echo 'test result: FAILED. 2 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out'",
        )
    });
    fs::write(flag_path(&e, "mix"), "").unwrap();
    let o = e.fde(&["report"]);
    assert_domain(&o, "mixed same name");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(
        !text(&o).contains("回帰ベースライン: 退行なし"),
        "{}",
        show(&o)
    );
}

#[test]
fn r2_fake_ok_line_with_mismatching_test_result_total_is_undetermined() {
    // Two `ok` lines but the real summary says only 1 passed: a forged line.
    let e = clean_with_baseline(|e| {
        cmd_normal_unless(
            &flag_path(e, "forge"),
            "echo 'test a::x ... ok'; echo 'test a::y ... ok'; \
             echo 'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out'",
        )
    });
    fs::write(flag_path(&e, "forge"), "").unwrap();
    let o = e.fde(&["report"]);
    assert_domain(&o, "count mismatch");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(
        !text(&o).contains("回帰ベースライン: 退行なし"),
        "{}",
        show(&o)
    );
}

#[test]
fn r2_test_lines_without_any_test_result_line_is_undetermined() {
    let e = clean_with_baseline(|e| {
        cmd_normal_unless(
            &flag_path(e, "nosummary"),
            "echo 'test a::x ... ok'; echo 'test a::y ... ok'",
        )
    });
    fs::write(flag_path(&e, "nosummary"), "").unwrap();
    let o = e.fde(&["report"]);
    assert_domain(&o, "no test result line");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(
        !text(&o).contains("回帰ベースライン: 退行なし"),
        "{}",
        show(&o)
    );
}

#[test]
fn r2_head_moving_during_rerun_is_undetermined_exit_2() {
    let e = clean_with_baseline(|e| {
        cmd_normal_unless(
            &flag_path(e, "move"),
            &format!(
                "git -c user.name=t -c user.email=t@t commit -q --allow-empty -m x; {}",
                lines(&[("a::x", "ok"), ("a::y", "ok")])
            ),
        )
    });
    fs::write(flag_path(&e, "move"), "").unwrap();
    let o = e.fde(&["report"]);
    assert_domain(&o, "head moved during rerun");
    assert_eq!(code(&o), Some(2), "{}", show(&o));
}

#[test]
fn r2_baseline_but_unratified_target_is_unratified_and_cmd_not_rerun() {
    let e = clean_with_baseline(|e| cmd_y_fails_when(&flag_path(e, "reg")));
    fs::write(flag_path(&e, "reg"), "").unwrap();
    let mut s = fs::read_to_string(&e.spec).unwrap();
    s.push_str("\n# changed after ratification\n");
    fs::write(&e.spec, s).unwrap();
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert_domain(&o, "unratified report");
    assert!(t.contains("ratification: UNRATIFIED"), "{}", show(&o));
    assert!(
        !t.contains("回帰ベースライン: 退行"),
        "CMD must not be re-run on an unratified target: {}",
        show(&o)
    );
}

#[test]
fn r2_report_shows_cmd_head_failed_count_and_exit_status() {
    let cmd = "echo 'test a::x ... ok'; echo 'test a::z1 ... FAILED'; \
               echo 'test a::z2 ... FAILED'; \
               echo 'test result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out'; \
               exit 77";
    let e = clean_with_baseline(|_| cmd.to_owned());
    let h = head(&e);
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(t.contains(cmd), "CMD verbatim: {}", show(&o));
    assert!(t.contains(&h), "baseline HEAD: {}", show(&o));
    let rest = t.replace(cmd, "");
    assert!(
        rest.lines()
            .any(|l| l.contains("FAILED") && l.contains('2')),
        "baseline FAILED count (2) outside the CMD echo: {}",
        show(&o)
    );
    assert!(
        rest.contains("77"),
        "baseline exit status 77 outside the CMD echo: {}",
        show(&o)
    );
}

// ------------------------- R2: stale / cache -------------------------------

#[test]
fn r2_stale_after_reratify_at_new_head_is_undetermined_not_unset() {
    let e = ratified();
    let b = baseline(&e, "echo 'test a::x ... ok'");
    assert_domain(&b, "setup baseline");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
    commit_empty(&e);
    re_ratify(&e);
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(t.contains("回帰ベースライン: stale"), "{}", show(&o));
    assert!(!t.contains("回帰ベースライン: 未設定"), "{}", show(&o));
    assert_eq!(code(&o), Some(2), "{}", show(&o));
}

#[test]
fn r2_stale_after_reratify_with_changed_spec_is_undetermined() {
    let e = ratified();
    let b = baseline(&e, "echo 'test a::x ... ok'");
    assert_domain(&b, "setup baseline");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
    let mut s = fs::read_to_string(&e.spec).unwrap();
    s.push_str("\n# changed, then re-ratified\n");
    fs::write(&e.spec, s).unwrap();
    re_ratify(&e);
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert!(t.contains("回帰ベースライン: stale"), "{}", show(&o));
    assert!(!t.contains("回帰ベースライン: 未設定"), "{}", show(&o));
    assert_eq!(code(&o), Some(2), "{}", show(&o));
}

#[test]
fn r2_cache_hit_skips_rerun_and_says_so() {
    let e = clean_with_baseline(|e| cmd_y_fails_when(&flag_path(e, "reg")));
    let h = head(&e);
    let first = e.fde(&["report"]);
    assert_eq!(code(&first), Some(0), "first report: {}", show(&first));
    assert!(
        text(&first).contains("回帰ベースライン: 退行なし (2 件比較)"),
        "{}",
        show(&first)
    );
    // Same baseline sha, same HEAD, clean tree: a re-run would now regress.
    fs::write(flag_path(&e, "reg"), "").unwrap();
    let second = e.fde(&["report"]);
    let t = text(&second);
    assert!(
        t.contains(&format!("キャッシュ使用 (HEAD {h}")),
        "cache notice: {}",
        show(&second)
    );
    assert!(
        t.contains("回帰ベースライン: 退行なし (2 件比較)"),
        "cached result reused, CMD not re-run: {}",
        show(&second)
    );
    assert_eq!(code(&second), Some(0), "{}", show(&second));
}

#[test]
fn r2_cache_miss_when_dirty_reruns() {
    let e = clean_with_baseline(|e| cmd_y_fails_when(&flag_path(e, "reg")));
    let first = e.fde(&["report"]);
    assert_eq!(code(&first), Some(0), "first report: {}", show(&first));
    fs::write(flag_path(&e, "reg"), "").unwrap();
    // Dirty tracked file: the cache must not be used.
    fs::write(e.root().join("README.md"), "dirty edit\n").unwrap();
    let o = e.fde(&["report"]);
    let t = text(&o);
    assert_domain(&o, "dirty rerun");
    assert!(!t.contains("キャッシュ使用"), "{}", show(&o));
    assert!(
        t.contains("回帰ベースライン: 退行"),
        "re-run saw it: {}",
        show(&o)
    );
    assert_ne!(code(&o), Some(0), "{}", show(&o));
}

#[test]
fn r2_undetermined_result_is_not_cached() {
    let e = clean_with_baseline(|e| cmd_normal_unless(&flag_path(e, "noise"), "echo hello"));
    fs::write(flag_path(&e, "noise"), "").unwrap();
    let bad = e.fde(&["report"]);
    assert_eq!(code(&bad), Some(2), "premise: {}", show(&bad));
    fs::remove_file(flag_path(&e, "noise")).unwrap();
    let o = e.fde(&["report"]);
    assert_eq!(
        code(&o),
        Some(0),
        "an undeterminable run must not be replayed from the cache: {}",
        show(&o)
    );
    assert!(
        text(&o).contains("回帰ベースライン: 退行なし (2 件比較)"),
        "{}",
        show(&o)
    );
}

// ------------------------------- R3 ----------------------------------------

#[test]
fn r3_no_baseline_says_unset_and_keeps_exit_0_when_clean() {
    let e = ratified();
    red_then_green(&e);
    let o = e.fde(&["report"]);
    assert!(
        text(&o).contains("回帰ベースライン: 未設定"),
        "{}",
        show(&o)
    );
    assert_eq!(code(&o), Some(0), "{}", show(&o));
}

#[test]
fn r3_no_baseline_says_unset_and_keeps_nonzero_when_unresolved() {
    let e = ratified();
    let o = e.fde(&["report"]);
    assert!(
        text(&o).contains("回帰ベースライン: 未設定"),
        "{}",
        show(&o)
    );
    assert_eq!(code(&o), Some(1), "{}", show(&o));
}

#[test]
fn r3_corrupt_baseline_is_undetermined_not_unset() {
    let e = clean_with_baseline(|_| lines(&[("a::x", "ok")]));
    let recs = records(&e);
    fs::write(e.state.path.join(&recs[0].0), "{ not json").unwrap();
    let o = e.fde(&["report"]);
    assert_eq!(code(&o), Some(2), "{}", show(&o));
    assert!(
        !text(&o).contains("回帰ベースライン: 未設定"),
        "{}",
        show(&o)
    );
}

#[test]
fn r3_corrupt_baseline_is_undetermined_even_when_requirements_incomplete() {
    let e = ratified();
    let b = baseline(&e, &lines(&[("a::x", "ok")]));
    assert_domain(&b, "setup baseline");
    assert_eq!(code(&b), Some(0), "setup baseline: {}", show(&b));
    let recs = records(&e);
    assert_eq!(recs.len(), 1);
    fs::write(e.state.path.join(&recs[0].0), "{ not json").unwrap();
    let o = e.fde(&["report"]);
    assert_eq!(
        code(&o),
        Some(2),
        "a corrupt record needs no rerun, so it is judged even when incomplete: {}",
        show(&o)
    );
    assert!(
        !text(&o).contains("回帰ベースライン: 未設定"),
        "{}",
        show(&o)
    );
}
