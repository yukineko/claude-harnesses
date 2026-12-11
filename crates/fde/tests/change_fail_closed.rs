// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R3 of spec fde-change: when it cannot be decided that a requirement is
//! unchanged, it counts as changed and nothing is carried; the ratification
//! itself still succeeds or is refused exactly as today (0.1.96). Every case is
//! run through all three ratify paths. Run:
//! `cargo test -p fde --test change_fail_closed`.
//!
//! Cases (each re-ratifies after an edit of R1 that would otherwise carry R2):
//! old ratification.json unreadable (a trailing byte); R2's old fingerprint
//! replaced by 63 hex digits, by uppercase hex, and removed; the new spec no
//! longer parses; the ratification head is not an ancestor of HEAD. The
//! positive control (intact state carries R2) is what keeps the cases from
//! being vacuous.
//!
//! "Exactly as today" is pinned by the 0.1.96 exit codes observed on
//! 2026-12-12, one per ratify path (`TODAY_BAD_SPEC`): a spec that is not TOML
//! is not refused by plain `fde ratify` (it only hashes the bytes).
//!
//! Where the per-requirement fingerprints sit in ratification.json is the
//! implementer's choice (spec A2), so the tampering finds them: the 64-hex
//! values that differ between two ratifications of specs that differ only in
//! R2's statement (minus the whole-spec `/fingerprint`). Before the
//! implementation there are none, so those cases run un-tampered and fail on
//! the missing `changed (cannot decide` line; `ratification_json_carries_...`
//! states the premise on its own.
//!
//! Not tested: "a history comparison that fails" other than "R_old is not an
//! ancestor" (git cannot be made to fail from outside without breaking the
//! other steps).

mod change_support;
mod common;
mod deliver_support;

use std::fs;

use change_support::*;
use common::{code, run_fde, show, stderr, stdout};

const IDS: [&str; 4] = ["R1", "R2", "R3", "R4"];

/// Exit code of `fde ratify` for a new spec that is not TOML, per path, at 0.1.96.
fn today_bad_spec(mode: Mode) -> i32 {
    match mode {
        Mode::Plain => 0,
        Mode::ByAsk => 2,
        Mode::Delegated => 2,
    }
}

/// Exit code of the re-ratification when the OLD ratification.json has a
/// trailing byte, at 0.1.96: the delegated path refuses (undetermined, 2).
fn today_corrupt_old(mode: Mode) -> i32 {
    match mode {
        Mode::Plain => 0,
        Mode::ByAsk => 0,
        Mode::Delegated => 2,
    }
}

fn fixture(mode: Mode) -> (Ch, Spec) {
    let spec = Spec::std();
    let ch = Ch::new(mode, &spec);
    ch.done("R1", "R1-a");
    ch.done("R2", "R2-a");
    (ch, spec)
}

fn edited(spec: &Spec) -> Spec {
    spec.clone().set_statement("R1", "firsT")
}

fn each(f: impl Fn(Mode, &mut Vec<String>)) {
    let mut p = Vec::new();
    for m in MODES {
        f(m, &mut p);
    }
    assert_no_problems(p);
}

fn note(p: &mut Vec<String>, mode: Mode, what: &str, ok: bool, detail: impl FnOnce() -> String) {
    if !ok {
        p.push(format!("[{mode:?}] {what}: {}", detail()));
    }
}

/// The checks every "cannot decide" case shares, after the re-ratification `out`.
fn not_carried(
    ch: &Ch,
    mode: Mode,
    out: &std::process::Output,
    p: &mut Vec<String>,
    label: &str,
    today: i32,
) {
    note(
        p,
        mode,
        &format!("{label}: re-ratify ends as today (exit {today})"),
        code(out) == Some(today),
        || show(out),
    );
    if today != 0 {
        // Refused exactly as today: a reason, nothing carried, nothing recorded.
        note(
            p,
            mode,
            &format!("{label}: the refusal states a reason"),
            !stderr(out).trim().is_empty(),
            || show(out),
        );
        note(
            p,
            mode,
            &format!("{label}: no `(carried over)` line"),
            !stdout(out).contains("(carried over)"),
            || stdout(out),
        );
        let g = ch.probe_green("R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            &format!("{label}: green R2 refused (nothing carried)"),
            refused_before_run(&g),
            || show(&g),
        );
        return;
    }
    let m = classify(&stdout(out), &IDS);
    note(
        p,
        mode,
        &format!("{label}: R2 is reported `changed (cannot decide`"),
        m.get("R2") == Some(&Class::CannotDecide),
        || format!("{m:?} in {:?}", stdout(out)),
    );
    note(
        p,
        mode,
        &format!("{label}: no `(carried over)` line is printed"),
        !stdout(out).contains("(carried over)"),
        || stdout(out),
    );
    let v = ch.verify();
    note(
        p,
        mode,
        &format!("{label}: verify reports R2 unmeasured"),
        names_unmeasured(&v, "R2"),
        || show(&v),
    );
    let g = ch.probe_green("R2", &ch.cmd("R2-a"));
    note(
        p,
        mode,
        &format!("{label}: green R2 is refused (nothing was carried)"),
        refused_before_run(&g),
        || show(&g),
    );
}

// ------------------------------------------------------------------ the premise

#[test]
fn ratification_json_carries_per_requirement_fingerprints() {
    // Premise of the tampering cases (fails now): two ratifications that differ
    // only in R2's statement differ in some 64-hex value besides `/fingerprint`.
    let paths = req_fp_paths(Mode::Plain, &Spec::std(), "R2");
    assert!(
        !paths.is_empty(),
        "ratification.json must carry R2's requirement fingerprint (A2)"
    );
    let other = req_fp_paths(Mode::Plain, &Spec::std(), "R1");
    assert!(
        !other.is_empty() && other.iter().all(|x| !paths.contains(x)),
        "R1's and R2's fingerprints sit in different places: {other:?} vs {paths:?}"
    );
}

// ------------------------------------------------------------------ positive control

#[test]
fn control_with_intact_state_the_same_edit_carries_r2() {
    each(|mode, p| {
        let (ch, spec) = fixture(mode);
        ch.set_spec(&edited(&spec));
        let out = ch.ratify();
        note(p, mode, "re-ratify succeeds", code(&out) == Some(0), || {
            show(&out)
        });
        let s = stdout(&out);
        let m = classify(&s, &IDS);
        note(
            p,
            mode,
            "R2 is `unchanged (carried over)`",
            m.get("R2") == Some(&Class::Carried),
            || format!("{m:?} in {s:?}"),
        );
        note(
            p,
            mode,
            "R1 is `changed`",
            m.get("R1") == Some(&Class::Changed),
            || format!("{m:?} in {s:?}"),
        );
        for id in ["R1", "R2"] {
            let n = s
                .lines()
                .filter(|l| l.split(|c: char| !c.is_alphanumeric()).any(|w| w == id))
                .count();
            note(
                p,
                mode,
                &format!("exactly one line for {id}"),
                n == 1,
                || format!("{n} in {s:?}"),
            );
        }
        // What the output states is written: the carried RED takes a GREEN.
        // test-weakening-justified: `fde evidence green` cannot run in the test
        // sandbox, so the GREEN is seeded and "green R2 exits 0" is untestable
        // here. The claim "carried over" is checked through verify: with the
        // carried CMD's GREEN in the ledger R2 is neither unmeasured nor unresolved.
        ch.seed("green", "R2", &ch.cmd("R2-a"));
        let v = ch.verify();
        note(
            p,
            mode,
            "the stated carry-over is real (R2 is complete once its GREEN is there)",
            !names_unmeasured(&v, "R2") && !names_unresolved(&v, "R2"),
            || show(&v),
        );
    });
}

// ------------------------------------------------------------------ the cases

#[test]
fn an_unreadable_old_ratification_carries_nothing() {
    each(|mode, p| {
        let (ch, spec) = fixture(mode);
        let mut bytes = fs::read(ch.ratification_path()).unwrap();
        bytes.push(b'x');
        fs::write(ch.ratification_path(), bytes).unwrap();
        ch.set_spec(&edited(&spec));
        let out = ch.ratify();
        not_carried(&ch, mode, &out, p, "trailing byte", today_corrupt_old(mode));
    });
}

/// An old ratification.json that is valid JSON with a string fingerprint but
/// that `fde` itself calls corrupt (`fde status` exits 2, `ratification.json is
/// corrupt`) is "cannot be read" for R3: nothing is carried. A lenient plan
/// reader that picks the fields it needs out of such a file carries R2.
#[test]
fn an_old_ratification_that_fde_itself_reports_corrupt_carries_nothing() {
    each(|mode, p| {
        let (ch, spec) = fixture(mode);
        let mut v = ch.ratification();
        v["dirty"] = serde_json::json!("garbage");
        v["bogus"] = serde_json::json!(1);
        fs::write(
            ch.ratification_path(),
            serde_json::to_vec_pretty(&v).unwrap(),
        )
        .unwrap();
        let st = ch.fde(&["status"]);
        assert!(
            code(&st) == Some(2) && stderr(&st).contains("ratification.json is corrupt"),
            "premise: fde itself calls the file corrupt: {}",
            show(&st)
        );
        ch.set_spec(&edited(&spec));
        let out = ch.ratify();
        not_carried(
            &ch,
            mode,
            &out,
            p,
            "corrupt by schema",
            today_corrupt_old(mode),
        );
    });
}

#[test]
fn a_malformed_or_missing_old_requirement_fingerprint_carries_nothing() {
    each(|mode, p| {
        for label in ["63 hex digits", "uppercase hex", "missing"] {
            let paths = req_fp_paths(mode, &Spec::std(), "R2");
            let (ch, spec) = fixture(mode);
            for ptr in &paths {
                let cur = ch
                    .ratification()
                    .pointer(ptr)
                    .and_then(|x| x.as_str().map(str::to_owned))
                    .unwrap();
                match label {
                    "63 hex digits" => set_json_string(&ch.ratification_path(), ptr, &cur[..63]),
                    "uppercase hex" => {
                        set_json_string(&ch.ratification_path(), ptr, &cur.to_uppercase())
                    }
                    _ => remove_json(&ch.ratification_path(), ptr),
                }
            }
            // When the mutation leaves a file that `fde status` itself calls
            // corrupt (the ByAsk case also removes `asked.fingerprint`), the
            // whole old ratification "cannot be read" (spec R3), so R1 is
            // `changed (cannot decide` too; otherwise R1 is plainly `changed`.
            let st = ch.fde(&["status"]);
            let unreadable = code(&st) == Some(2) && stderr(&st).contains("is corrupt");
            ch.set_spec(&edited(&spec));
            let out = ch.ratify();
            not_carried(&ch, mode, &out, p, label, 0);
            let m = classify(&stdout(&out), &IDS);
            let want_r1 = if unreadable {
                Class::CannotDecide
            } else {
                Class::Changed
            };
            note(
                p,
                mode,
                &format!("{label}: R1 (edited) is {want_r1:?} (old file unreadable: {unreadable})"),
                m.get("R1") == Some(&want_r1),
                || format!("{m:?}"),
            );
        }
    });
}

#[test]
fn a_new_spec_that_does_not_parse_is_handled_as_today_and_carries_nothing() {
    each(|mode, p| {
        let (ch, _spec) = fixture(mode);
        let ledger = ch.ledger_bytes();
        ch.set_raw("[[[ this is not toml");
        let out = ch.ratify();
        note(
            p,
            mode,
            "exit code is the one of 0.1.96",
            code(&out) == Some(today_bad_spec(mode)),
            || show(&out),
        );
        note(
            p,
            mode,
            "no carry-over is stated",
            !stdout(&out).contains("(carried over)"),
            || stdout(&out),
        );
        note(
            p,
            mode,
            "ledger untouched",
            ch.ledger_bytes() == ledger,
            || "ledger changed".into(),
        );
        let g = ch.probe_green("R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "green R2 refused: nothing carried",
            refused_before_run(&g),
            || show(&g),
        );
        if code(&out) != Some(0) {
            note(
                p,
                mode,
                "a refusal states its reason",
                !stderr(&out).trim().is_empty(),
                || show(&out),
            );
        }
    });
}

#[test]
fn a_ratification_head_that_is_not_an_ancestor_of_head_carries_nothing() {
    each(|mode, p| {
        let spec = Spec::std();
        let ch = Ch::new(mode, &spec);
        let c0 = ch.head();
        // R_old will be C1: re-ratify the same bytes after a new commit.
        ch.commit("c1");
        let again = ch.ratify();
        note(
            p,
            mode,
            "premise: same-bytes re-ratify at C1",
            code(&again) == Some(0),
            || show(&again),
        );
        ch.done("R1", "R1-a");
        ch.done("R2", "R2-a");
        // Sibling history: C1 is no longer an ancestor of HEAD.
        ch.reset_hard(&c0);
        let c2 = ch.commit("c2-sibling");
        note(
            p,
            mode,
            "premise: HEAD moved to a sibling",
            c2 != c0,
            || c2.clone(),
        );
        ch.set_spec(&edited(&spec));
        let out = ch.ratify();
        note(
            p,
            mode,
            "re-ratify succeeds as today",
            code(&out) == Some(0),
            || show(&out),
        );
        let m = classify(&stdout(&out), &IDS);
        note(
            p,
            mode,
            "R2 is not carried over",
            m.get("R2") != Some(&Class::Carried) && m.contains_key("R2"),
            || format!("{m:?} in {:?}", stdout(&out)),
        );
        let v = ch.verify();
        note(
            p,
            mode,
            "verify exits 2 or 1, never 0",
            matches!(code(&v), Some(1) | Some(2)),
            || show(&v),
        );
        let g = ch.probe_green("R2", &ch.cmd("R2-a"));
        note(
            p,
            mode,
            "green R2 refused (no carried RED)",
            refused_before_run(&g),
            || show(&g),
        );
        let _ = run_fde;
    });
}
