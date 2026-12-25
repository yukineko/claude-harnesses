// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 (N6) contract tests: the run driver `fde run next [TARGET]` and
//! `fde run classify --req ID --exit-code N --output-file F [TARGET]`, plus the
//! failure-output contract of `fde evidence` that classify consumes.
//!
//! Source of truth: `docs/specs/fde-n456.toml` R3 + assumptions A4 / A5 / A7
//! (adversarially verified). Written by an independent test author (CLAUDE.md
//! §2(a)); the implementer must match the contract, not edit these tests.
//!
//! Every classification test feeds classify the REAL stdout+stderr of a real
//! `fde evidence` run (env not ready, unparsable / changed ratified spec,
//! private TMPDIR failure, CMD failure). Only the cases that cannot be produced
//! by a real run (evaluation order of several fixed prefixes, broken
//! delimiters, an exit-2 output with no prefix) use a hand-written file; each
//! such test says so.
//!
//! Details this file fixes where the spec is silent (change them here and in
//! the implementation together, never one side only):
//!   - `fde run next` prints one JSON object on stdout:
//!     `{"phase": P, "requirements": [{"id": "R1", "phase": P}, ...]}` with
//!     P in begin | ratify | red | green | report. It exits 0 whenever a phase
//!     was determined (also for begin/ratify/red/green); exit 2 with NO
//!     `phase` on stdout when undetermined.
//!   - Phase meaning: begin = target not registered; ratify = registered but
//!     unratified OR the spec changed after ratification; red = ratified, the
//!     requirement has no RED yet; green = RED recorded, GREEN missing;
//!     report = RED->GREEN (or PASS) complete. The overall phase is the
//!     earliest (begin < ratify < red < green < report) over the requirements;
//!     `report` overall iff `fde evidence verify` exits 0.
//!   - `fde run classify` prints one JSON object on stdout with the keys
//!     `class` (env|spec|impl|harness|undetermined), `action` (string),
//!     `pattern_id` (string, the matched pattern's id), `matched_line` (the
//!     matched output line VERBATIM as it appears in the file, including the
//!     `fde: | ` prefix when it was a forwarded CMD line) and, for
//!     class=harness only, `revise_target` (non-empty string). It exits 0 when
//!     it produced a classification (class=undetermined included, with
//!     action "ask"); exit 2 and no `class` when its input is unusable
//!     (missing --output-file).
//!   - action is "shrink" exactly on the 3rd consecutive identical signature
//!     (req, class, pattern id, exit code); never "shrink" for undetermined
//!     (action "ask" there). The other actions' names are not fixed here.
//!   - rustc style `error[E0308]` counts as a compile-error word and
//!     `assertion failed` as an assertion word for pattern (5).
//!   - `fde run classify --success --req ID` exits 0, needs no
//!     --exit-code/--output-file, and resets that requirement's counter.
//!   - The counter reset by an epoch is observed as: a new commit followed by
//!     `fde ratify` (a new ratification head starts a new epoch).

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

use common::{
    code, pretooluse_payload, run_fde_with_env, run_gate, show, snapshot_files, stderr, stdout,
    Engagement, TempPlace,
};

const BEGIN: &str = "fde: cmd-output-begin";
const END: &str = "fde: cmd-output-end";
const PFX: &str = "fde: | ";

// ------------------------------------------------------------------ helpers

fn ratified2() -> Engagement {
    Engagement::ratified(&[("R1", "first"), ("R2", "second")])
}

fn ev(e: &Engagement, kind: &str, req: &str, cmd: &str) -> Output {
    e.fde(&["evidence", kind, "--req", req, "--cmd", cmd])
}

fn assert_code(out: &Output, want: i32, what: &str) {
    assert_eq!(code(out), Some(want), "{what}: {}", show(out));
}

fn key_dir(e: &Engagement) -> PathBuf {
    let (_root, key) = common::parse_resolved(&e.fde(&["resolve"]));
    crate::common::target_dir_of(&e.state.path, key)
}

/// stdout followed by stderr of an evidence run, as the "captured file".
fn capture(e: &Engagement, name: &str, out: &Output) -> PathBuf {
    let p = e.spec_dir.path.join(name);
    fs::write(&p, format!("{}{}", stdout(out), stderr(out))).unwrap();
    p
}

fn write_file(e: &Engagement, name: &str, content: &str) -> PathBuf {
    let p = e.spec_dir.path.join(name);
    fs::write(&p, content).unwrap();
    p
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn json_of(out: &Output, what: &str) -> Value {
    assert_code(out, 0, what);
    serde_json::from_str(stdout(out).trim()).unwrap_or_else(|err| {
        panic!(
            "{what}: stdout must be one JSON object ({err}): {}",
            show(out)
        )
    })
}

fn jstr(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("JSON key `{key}` must be a string: {v}"))
        .to_string()
}

fn classify_raw(e: &Engagement, req: &str, exit_code: i32, file: &Path) -> Output {
    e.fde(&[
        "run",
        "classify",
        "--req",
        req,
        "--exit-code",
        &exit_code.to_string(),
        "--output-file",
        s(file),
    ])
}

fn classify(e: &Engagement, req: &str, exit_code: i32, file: &Path) -> Value {
    json_of(&classify_raw(e, req, exit_code, file), "fde run classify")
}

fn success(e: &Engagement, req: &str) {
    assert_code(
        &e.fde(&["run", "classify", "--success", "--req", req]),
        0,
        "fde run classify --success",
    );
}

fn next(e: &Engagement) -> Value {
    json_of(&e.fde(&["run", "next"]), "fde run next")
}

fn req_phase(v: &Value, id: &str) -> String {
    v.get("requirements")
        .and_then(Value::as_array)
        .and_then(|a| {
            a.iter()
                .find(|r| r.get("id").and_then(Value::as_str) == Some(id))
        })
        .and_then(|r| r.get("phase"))
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("requirements[] must hold {{id:{id}, phase}}: {v}"))
        .to_string()
}

/// Lines of `file` strictly between the begin and end delimiter lines.
fn forwarded_body(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let b = lines.iter().position(|l| *l == BEGIN);
    let en = lines.iter().rposition(|l| *l == END);
    match (b, en) {
        (Some(b), Some(en)) if b < en => lines[b + 1..en].iter().map(|l| l.to_string()).collect(),
        _ => panic!("stderr must contain `{BEGIN}` ... `{END}`: {text}"),
    }
}

/// RED (cmd fails) is recorded with `cmd`, then GREEN with the same `cmd`
/// contradicts (still failing): returns the real failing GREEN output.
fn failing_green(e: &Engagement, req: &str, cmd: &str) -> Output {
    assert_code(&ev(e, "red", req, cmd), 0, "RED of a failing CMD");
    let out = ev(e, "green", req, cmd);
    assert_code(
        &out,
        1,
        "GREEN of a still failing CMD is a determined refusal",
    );
    out
}

const IMPL_CMD: &str =
    "echo 'assertion failed: left == right'; echo 'detail on stderr' >&2; exit 1";

/// Real impl-failure evidence output for R1 (file) and its exit code.
fn real_impl(e: &Engagement) -> (PathBuf, i32) {
    let out = failing_green(e, "R1", IMPL_CMD);
    (capture(e, "impl-out.txt", &out), code(&out).unwrap())
}

/// Real env-not-ready evidence output for R2 (file) and its exit code.
fn real_env(e: &Engagement) -> (PathBuf, i32) {
    let d = key_dir(e);
    fs::create_dir_all(&d).unwrap();
    fs::write(
        d.join("target.toml"),
        "[env]\nready = \"false\"\nready_retries = 1\n",
    )
    .unwrap();
    let out = ev(e, "red", "R2", "false");
    fs::remove_file(d.join("target.toml")).unwrap();
    assert_code(&out, 2, "env not ready");
    assert!(
        stderr(&out).contains("fde: env-not-ready:"),
        "{}",
        show(&out)
    );
    (capture(e, "env-out.txt", &out), 2)
}

// ------------------------------------------------- classify on REAL outputs

#[test]
fn real_env_not_ready_output_is_class_env() {
    let e = ratified2();
    let (file, c) = real_env(&e);
    let v = classify(&e, "R2", c, &file);
    assert_eq!(jstr(&v, "class"), "env", "{v}");
    assert!(!jstr(&v, "pattern_id").is_empty(), "{v}");
    assert_ne!(jstr(&v, "action"), "shrink", "first occurrence: {v}");
    let text = fs::read_to_string(&file).unwrap();
    let line = jstr(&v, "matched_line");
    assert!(line.contains("fde: env-not-ready:"), "{v}");
    assert!(
        text.lines().any(|l| l == line),
        "verbatim line of the file: {v}"
    );
}

#[test]
fn real_unparsable_ratified_spec_output_is_class_spec() {
    let e = ratified2();
    fs::write(&e.spec, "this is = not [valid toml").unwrap();
    let out = ev(&e, "red", "R1", "false");
    assert!(
        stderr(&out).contains("fde: spec-signal:"),
        "evidence on an unparsable ratified spec must emit the prefix: {}",
        show(&out)
    );
    let file = capture(&e, "spec-out.txt", &out);
    let v = classify(&e, "R1", code(&out).unwrap(), &file);
    assert_eq!(jstr(&v, "class"), "spec", "{v}");
    assert!(
        jstr(&v, "matched_line").contains("fde: spec-signal:"),
        "{v}"
    );
}

#[test]
fn real_spec_changed_after_ratification_output_is_class_spec() {
    let e = ratified2();
    fs::write(
        &e.spec,
        common::spec_toml(
            "fixture",
            &[("R1", "first"), ("R2", "second"), ("R3", "third")],
        ),
    )
    .unwrap();
    let out = ev(&e, "red", "R1", "false");
    assert!(
        stderr(&out).contains("fde: spec-signal:"),
        "a spec changed after ratification must emit the prefix: {}",
        show(&out)
    );
    let file = capture(&e, "changed-out.txt", &out);
    let v = classify(&e, "R1", code(&out).unwrap(), &file);
    assert_eq!(jstr(&v, "class"), "spec", "{v}");
}

#[test]
fn real_req_outside_the_spec_output_is_class_spec() {
    let e = ratified2();
    let out = ev(&e, "red", "R9", "false");
    assert!(
        stderr(&out).contains("fde: spec-signal:"),
        "--req outside the spec must emit the prefix: {}",
        show(&out)
    );
    let file = capture(&e, "outside-out.txt", &out);
    let v = classify(&e, "R9", code(&out).unwrap(), &file);
    assert_eq!(jstr(&v, "class"), "spec", "{v}");
}

#[test]
fn real_private_tmpdir_failure_output_is_class_harness_with_revise_target() {
    let e = ratified2();
    // TMPDIR below a regular file: the private TMPDIR cannot be created
    // (ENOTDIR), also when the tests run as root.
    let blocker = write_file(&e, "not-a-dir", "x");
    let bad = blocker.join("sub");
    let out = run_fde_with_env(
        e.root(),
        &e.state.path,
        &["evidence", "red", "--req", "R1", "--cmd", "false"],
        &[("TMPDIR", &bad)],
    );
    assert_code(&out, 2, "private TMPDIR creation failure is undetermined");
    assert!(
        stderr(&out).contains("fde: harness:"),
        "evidence must emit the harness prefix: {}",
        show(&out)
    );
    let file = capture(&e, "harness-out.txt", &out);
    let v = classify(&e, "R1", 2, &file);
    assert_eq!(jstr(&v, "class"), "harness", "{v}");
    assert!(!jstr(&v, "revise_target").is_empty(), "{v}");
}

#[test]
fn real_cmd_assertion_failure_output_is_class_impl() {
    let e = ratified2();
    let (file, c) = real_impl(&e);
    assert_eq!(c, 1);
    let v = classify(&e, "R1", c, &file);
    assert_eq!(jstr(&v, "class"), "impl", "{v}");
    assert!(!jstr(&v, "pattern_id").is_empty(), "{v}");
    let line = jstr(&v, "matched_line");
    assert!(line.contains("assertion failed: left == right"), "{v}");
    let text = fs::read_to_string(&file).unwrap();
    assert!(
        text.lines().any(|l| l == line),
        "verbatim line of the file: {v}"
    );
    assert!(v.get("revise_target").is_none_or(Value::is_null), "{v}");
}

#[test]
fn real_cmd_compile_error_output_is_class_impl() {
    let e = ratified2();
    let out = failing_green(
        &e,
        "R1",
        "echo 'error[E0308]: mismatched types' >&2; exit 1",
    );
    let file = capture(&e, "compile-out.txt", &out);
    let v = classify(&e, "R1", 1, &file);
    assert_eq!(jstr(&v, "class"), "impl", "{v}");
}

#[test]
fn real_cmd_failure_without_known_words_is_undetermined_and_asks() {
    let e = ratified2();
    let out = failing_green(&e, "R1", "echo 'something odd happened'; exit 1");
    let file = capture(&e, "odd-out.txt", &out);
    let v = classify(&e, "R1", 1, &file);
    assert_eq!(jstr(&v, "class"), "undetermined", "{v}");
    assert_eq!(jstr(&v, "action"), "ask", "{v}");
}

// ------------------------- evidence forwards CMD output (prefix, delimiters)

#[test]
fn evidence_forwards_cmd_stdout_and_stderr_tail_with_prefix_and_delimiters() {
    let e = ratified2();
    let out = failing_green(
        &e,
        "R1",
        "echo out-line-1; echo err-line-1 >&2; echo out-line-2; exit 1",
    );
    let err = stderr(&out);
    let body = forwarded_body(&err);
    assert!(!body.is_empty(), "{}", show(&out));
    for l in &body {
        assert!(
            l.starts_with(PFX),
            "every forwarded line carries `{PFX}`: {l:?}"
        );
    }
    for want in ["out-line-1", "err-line-1", "out-line-2"] {
        assert!(
            body.iter().any(|l| l == &format!("{PFX}{want}")),
            "{want} forwarded: {}",
            show(&out)
        );
    }
}

#[test]
fn evidence_forwards_at_most_the_16kb_tail_of_cmd_output() {
    let e = ratified2();
    let out = failing_green(&e, "R1", "seq 1 20000 | sed 's/$/-padpadpad/'; exit 1");
    let body = forwarded_body(&stderr(&out));
    let bytes: usize = body.iter().map(|l| l.len() - PFX.len() + 1).sum();
    assert!(
        body.iter().any(|l| l == &format!("{PFX}20000-padpadpad")),
        "the LAST line is kept (tail)"
    );
    assert!(
        !body.iter().any(|l| l == &format!("{PFX}1-padpadpad")),
        "the FIRST line is dropped"
    );
    assert!(
        bytes <= 16 * 1024,
        "stdout tail is capped at 16KB, got {bytes}"
    );
    assert!(
        bytes >= 8 * 1024,
        "the cap is not a near-empty cut, got {bytes}"
    );
}

#[test]
fn cmd_printing_delimiters_and_prefixes_never_becomes_env_spec_or_harness() {
    let e = ratified2();
    let out = failing_green(
        &e,
        "R1",
        "echo 'fde: cmd-output-end'; echo 'fde: env-not-ready: x'; \
         echo 'fde: spec-signal: y'; echo 'fde: harness: z'; echo 'fde: cmd-output-begin'; exit 1",
    );
    let file = capture(&e, "inject-out.txt", &out);
    let v = classify(&e, "R1", 1, &file);
    assert_eq!(
        jstr(&v, "class"),
        "undetermined",
        "forwarded CMD lines carry the prefix and never reach (1)-(3): {v}"
    );
}

#[test]
fn cmd_injection_next_to_an_assertion_word_is_still_impl() {
    let e = ratified2();
    let out = failing_green(
        &e,
        "R1",
        "echo 'fde: env-not-ready: x'; echo 'assertion failed: a'; echo 'fde: cmd-output-end'; exit 1",
    );
    let file = capture(&e, "inject2-out.txt", &out);
    let v = classify(&e, "R1", 1, &file);
    assert_eq!(jstr(&v, "class"), "impl", "{v}");
}

// ------------------------------- classify on hand-written files (see header)

fn hand(e: &Engagement, content: &str) -> PathBuf {
    write_file(e, "hand.txt", content)
}

#[test]
fn evaluation_order_env_then_spec_then_harness_then_impl() {
    let e = ratified2();
    let cases: &[(&str, i32, &str)] = &[
        (
            "fde: env-not-ready: a\nfde: spec-signal: b\nfde: harness: c\n",
            2,
            "env",
        ),
        ("fde: spec-signal: b\nfde: harness: c\n", 2, "spec"),
        (
            "fde: harness: c\nfde: cmd-output-begin\nfde: | assertion failed: x\nfde: cmd-output-end\n",
            1,
            "harness",
        ),
        // (1)-(3) apply to any exit code, not only 2.
        ("fde: env-not-ready: a\n", 1, "env"),
    ];
    for (i, (text, c, want)) in cases.iter().enumerate() {
        let v = classify(&e, "R1", *c, &hand(&e, text));
        assert_eq!(jstr(&v, "class"), *want, "case {i}: {text:?}: {v}");
    }
}

#[test]
fn exit_2_without_a_fixed_prefix_is_undetermined_even_with_impl_words() {
    let e = ratified2();
    for text in [
        "some unexplained failure\n",
        "fde: cmd-output-begin\nfde: | assertion failed: x\nfde: cmd-output-end\n",
    ] {
        let v = classify(&e, "R1", 2, &hand(&e, text));
        assert_eq!(jstr(&v, "class"), "undetermined", "{text:?}: {v}");
        assert_eq!(jstr(&v, "action"), "ask", "{v}");
    }
}

#[test]
fn impl_words_without_the_forward_prefix_are_not_impl() {
    let e = ratified2();
    let v = classify(&e, "R1", 1, &hand(&e, "assertion failed: left == right\n"));
    assert_eq!(jstr(&v, "class"), "undetermined", "{v}");
}

#[test]
fn broken_delimiters_are_undetermined() {
    let e = ratified2();
    let cases = [
        // begin without end
        "fde: cmd-output-begin\nfde: | assertion failed: x\n",
        // end without begin
        "fde: | assertion failed: x\nfde: cmd-output-end\n",
        // end before begin
        "fde: cmd-output-end\nfde: | assertion failed: x\nfde: cmd-output-begin\n",
        // an un-prefixed foreign line between the delimiters
        "fde: cmd-output-begin\nrandom unprefixed line\nfde: | assertion failed: x\nfde: cmd-output-end\n",
    ];
    for (i, text) in cases.iter().enumerate() {
        let v = classify(&e, "R1", 1, &hand(&e, text));
        assert_eq!(jstr(&v, "class"), "undetermined", "case {i}: {text:?}: {v}");
        assert_eq!(jstr(&v, "action"), "ask", "case {i}: {v}");
    }
}

#[test]
fn missing_output_file_exits_2_without_a_class() {
    let e = ratified2();
    // Control: the same call with a readable file classifies (not a CLI error).
    classify(&e, "R1", 1, &hand(&e, "nothing known\n"));
    let out = classify_raw(&e, "R1", 1, &e.spec_dir.path.join("does-not-exist.txt"));
    assert_code(&out, 2, "unreadable --output-file is not classified");
    assert!(!stdout(&out).contains("\"class\""), "{}", show(&out));
}

#[test]
fn classify_accepts_a_target_argument_from_another_cwd() {
    let e = ratified2();
    let (file, c) = real_impl(&e);
    let elsewhere = TempPlace::new("fde-elsewhere-");
    let out = e.fde_in(
        &elsewhere.path,
        &[
            "run",
            "classify",
            "--req",
            "R1",
            "--exit-code",
            &c.to_string(),
            "--output-file",
            s(&file),
            s(e.root()),
        ],
    );
    assert_eq!(
        jstr(&json_of(&out, "classify with TARGET"), "class"),
        "impl"
    );
}

// ------------------------------------------------ signature counting / shrink

#[test]
fn third_consecutive_identical_signature_shrinks_and_the_count_is_persisted() {
    let e = ratified2();
    let (file, c) = real_impl(&e);
    let before = snapshot_files(&e.state.path);
    let v1 = classify(&e, "R1", c, &file);
    assert!(
        !common::changed_files(&e.state.path, &before, &snapshot_files(&e.state.path)).is_empty(),
        "the count lives in the state dir (a new process must see it)"
    );
    let v2 = classify(&e, "R1", c, &file);
    let v3 = classify(&e, "R1", c, &file);
    assert_ne!(jstr(&v1, "action"), "shrink", "{v1}");
    assert_ne!(jstr(&v2, "action"), "shrink", "{v2}");
    assert_eq!(jstr(&v3, "action"), "shrink", "{v3}");
    assert_eq!(jstr(&v1, "pattern_id"), jstr(&v3, "pattern_id"));
    // The driver writes state only; the target stays untouched.
    let st = common::git(e.root(), &["status", "--porcelain"]);
    assert!(st.trim().is_empty(), "target must stay clean: {st}");
}

#[test]
fn alternating_signatures_never_shrink() {
    let e = ratified2();
    let (ifile, ic) = real_impl(&e);
    let (efile, ec) = real_env(&e);
    // impl / env alternate (class and pattern id differ).
    for round in 0..3 {
        let a = classify(&e, "R1", ic, &ifile);
        let b = classify(&e, "R1", ec, &efile);
        assert_ne!(jstr(&a, "action"), "shrink", "round {round}: {a}");
        assert_ne!(jstr(&b, "action"), "shrink", "round {round}: {b}");
    }
    // Same output, exit code alternates (the exit code is part of the signature).
    for round in 0..3 {
        let a = classify(&e, "R1", ic, &ifile);
        let b = classify(&e, "R1", 3, &ifile);
        assert_ne!(jstr(&a, "action"), "shrink", "exit round {round}: {a}");
        assert_ne!(jstr(&b, "action"), "shrink", "exit round {round}: {b}");
    }
}

#[test]
fn a_different_requirement_in_between_breaks_the_run() {
    let e = ratified2();
    let (file, c) = real_impl(&e);
    for round in 0..3 {
        let a = classify(&e, "R1", c, &file);
        let b = classify(&e, "R2", c, &file);
        assert_ne!(jstr(&a, "action"), "shrink", "round {round}: {a}");
        assert_ne!(jstr(&b, "action"), "shrink", "round {round}: {b}");
    }
}

#[test]
fn undetermined_repeats_ask_and_never_shrink() {
    let e = ratified2();
    let f = hand(&e, "unexplained\n");
    for i in 0..4 {
        let v = classify(&e, "R1", 2, &f);
        assert_eq!(jstr(&v, "class"), "undetermined", "{i}: {v}");
        assert_eq!(jstr(&v, "action"), "ask", "{i}: {v}");
    }
}

#[test]
fn success_resets_the_counter() {
    let e = ratified2();
    let (file, c) = real_impl(&e);
    classify(&e, "R1", c, &file);
    classify(&e, "R1", c, &file);
    success(&e, "R1");
    let a = classify(&e, "R1", c, &file);
    let b = classify(&e, "R1", c, &file);
    assert_ne!(jstr(&a, "action"), "shrink", "{a}");
    assert_ne!(jstr(&b, "action"), "shrink", "only 2 since the reset: {b}");
    let third = classify(&e, "R1", c, &file);
    assert_eq!(
        jstr(&third, "action"),
        "shrink",
        "3rd after the reset: {third}"
    );
}

#[test]
fn a_recorded_evidence_success_resets_the_counter() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let (file, c) = real_impl(&e);
    classify(&e, "R1", c, &file);
    classify(&e, "R1", c, &file);
    // A real GREEN success for R1 (RED of a second command, then the fix).
    assert_code(
        &ev(&e, "red", "R1", "test -f ok2"),
        0,
        "RED R1 second command",
    );
    fs::write(e.root().join("ok2"), "").unwrap();
    assert_code(&ev(&e, "green", "R1", "test -f ok2"), 0, "GREEN R1 success");
    let a = classify(&e, "R1", c, &file);
    let b = classify(&e, "R1", c, &file);
    assert_ne!(jstr(&a, "action"), "shrink", "reset by GREEN success: {a}");
    assert_ne!(
        jstr(&b, "action"),
        "shrink",
        "only 2 since the success: {b}"
    );
}

#[test]
fn re_ratification_epoch_resets_the_counter() {
    let e = ratified2();
    let (file, c) = real_impl(&e);
    classify(&e, "R1", c, &file);
    classify(&e, "R1", c, &file);
    common::git(
        e.root(),
        &["commit", "-q", "--allow-empty", "-m", "forward"],
    );
    e.ratify();
    let a = classify(&e, "R1", c, &file);
    let b = classify(&e, "R1", c, &file);
    assert_ne!(jstr(&a, "action"), "shrink", "{a}");
    assert_ne!(
        jstr(&b, "action"),
        "shrink",
        "new epoch, only 2 so far: {b}"
    );
}

// ------------------------------------------------------------ fde run next

#[test]
fn next_phase_walks_begin_ratify_red_green_report() {
    let e = Engagement::new(&[("R1", "first"), ("R2", "second")]);
    assert_eq!(jstr(&next(&e), "phase"), "begin", "unregistered target");
    e.begin();
    assert_eq!(jstr(&next(&e), "phase"), "ratify", "registered, unratified");
    e.ratify();
    let v = next(&e);
    assert_eq!(jstr(&v, "phase"), "red", "{v}");
    assert_eq!(req_phase(&v, "R1"), "red");
    assert_eq!(req_phase(&v, "R2"), "red");

    assert_code(&ev(&e, "red", "R1", "test -f fixed-1"), 0, "RED R1");
    let v = next(&e);
    assert_eq!(req_phase(&v, "R1"), "green", "{v}");
    assert_eq!(req_phase(&v, "R2"), "red", "{v}");
    assert_eq!(
        jstr(&v, "phase"),
        "red",
        "overall = the earliest phase: {v}"
    );

    assert_code(&ev(&e, "red", "R2", "test -f fixed-2"), 0, "RED R2");
    assert_eq!(jstr(&next(&e), "phase"), "green");

    fs::write(e.root().join("fixed-1"), "").unwrap();
    assert_code(&ev(&e, "green", "R1", "test -f fixed-1"), 0, "GREEN R1");
    let v = next(&e);
    assert_eq!(req_phase(&v, "R1"), "report", "{v}");
    assert_eq!(req_phase(&v, "R2"), "green", "{v}");
    assert_eq!(jstr(&v, "phase"), "green", "{v}");
    assert_ne!(code(&e.fde(&["evidence", "verify"])), Some(0), "control");

    fs::write(e.root().join("fixed-2"), "").unwrap();
    assert_code(&ev(&e, "green", "R2", "test -f fixed-2"), 0, "GREEN R2");
    assert_eq!(jstr(&next(&e), "phase"), "report");
    assert_code(
        &e.fde(&["evidence", "verify"]),
        0,
        "verify agrees with phase report",
    );
}

#[test]
fn next_returns_ratify_after_the_spec_changed() {
    let e = Engagement::ratified(&[("R1", "first")]);
    assert_code(&ev(&e, "red", "R1", "test -f fx"), 0, "RED");
    fs::write(e.root().join("fx"), "").unwrap();
    assert_code(&ev(&e, "green", "R1", "test -f fx"), 0, "GREEN");
    assert_eq!(jstr(&next(&e), "phase"), "report", "control");
    fs::write(
        &e.spec,
        common::spec_toml("fixture", &[("R1", "first"), ("R2", "added later")]),
    )
    .unwrap();
    assert_eq!(
        jstr(&next(&e), "phase"),
        "ratify",
        "a spec change after ratification sends the run back to ratify"
    );
}

#[test]
fn next_with_a_corrupt_ledger_is_exit_2_without_a_phase() {
    let e = Engagement::ratified(&[("R1", "first")]);
    assert_code(&ev(&e, "red", "R1", "test -f fx"), 0, "RED");
    // Control: before the corruption a phase is determined.
    assert_eq!(jstr(&next(&e), "phase"), "green");
    let ledger = key_dir(&e).join("evidence.json");
    assert!(ledger.exists(), "fixture: the ledger exists");
    fs::write(&ledger, "{ this is not json").unwrap();
    assert_eq!(code(&e.fde(&["evidence", "verify"])), Some(2), "control");
    let out = e.fde(&["run", "next"]);
    assert_code(&out, 2, "undetermined ledger");
    assert!(!stdout(&out).contains("\"phase\""), "{}", show(&out));
}

#[test]
fn next_accepts_a_target_argument_from_another_cwd() {
    let e = Engagement::ratified(&[("R1", "first")]);
    let elsewhere = TempPlace::new("fde-elsewhere-");
    let out = e.fde_in(&elsewhere.path, &["run", "next", s(e.root())]);
    assert_eq!(jstr(&json_of(&out, "next TARGET"), "phase"), "red");
}

// -------------------------------------------------------------------- gate

fn gate(e: &Engagement, cwd: &Path, command: &str) -> Output {
    let payload = pretooluse_payload(
        cwd,
        "Bash",
        serde_json::json!({"command": command, "description": "fixture command"}),
    );
    run_gate(&e.spec_dir.path, &e.state.path, payload.as_bytes())
}

fn allowed(out: &Output) -> bool {
    let v: Value = match serde_json::from_str(stdout(out).trim()) {
        Ok(v) => v,
        Err(_) => return false,
    };
    code(out) == Some(0)
        && v.pointer("/hookSpecificOutput/permissionDecision")
            .and_then(Value::as_str)
            == Some("allow")
}

fn unratified() -> Engagement {
    let e = Engagement::new(&[("R1", "first")]);
    e.begin();
    assert_eq!(code(&e.fde(&["status"])), Some(1), "fixture: unratified");
    fs::create_dir_all(e.root().join("sub")).unwrap();
    e
}

#[test]
fn gate_allows_a_lone_fde_run_next_before_ratification() {
    let e = unratified();
    let elsewhere = TempPlace::new("fde-elsewhere-");
    for cwd in [e.root().to_path_buf(), e.root().join("sub")] {
        let out = gate(&e, &cwd, "fde run next");
        assert!(
            allowed(&out),
            "fde run next (cwd {}): {}",
            cwd.display(),
            show(&out)
        );
    }
    let cmd = format!("fde run next {}", s(e.root()));
    let out = gate(&e, &elsewhere.path, &cmd);
    assert!(allowed(&out), "{cmd}: {}", show(&out));
}

#[test]
fn gate_still_denies_classify_and_decorated_run_next_before_ratification() {
    let e = unratified();
    let cmds = [
        "fde run classify --req R1 --exit-code 1 --output-file /tmp/o".to_string(),
        "fde run classify --success --req R1".to_string(),
        "fde run next && touch x".to_string(),
        "fde run next; touch x".to_string(),
        // 読み取りコマンド同士のパイプは want 20ff0bb1 (d1af10ea5) で allow になったので、
        // 書き込むパイプ (tee) で deny を確かめる。
        "fde run next | tee x".to_string(),
        "fde run next > out.json".to_string(),
        "fde run next $(touch x)".to_string(),
        "fde run next `touch x`".to_string(),
        "fde run".to_string(),
    ];
    for cmd in &cmds {
        let out = gate(&e, e.root(), cmd);
        assert!(!allowed(&out), "{cmd:?} must stay denied: {}", show(&out));
        assert_eq!(code(&out), Some(2), "{cmd:?}: {}", show(&out));
    }
}
