// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 5 (docs/DESIGN-fde-stage4-sources.md): `fde intake done` on a
//! claimed task tagged `compass` records `compass outcome`.
//!
//! Real compass CLI shape (read from crates/compass/src/main.rs, 2026-12-14):
//! * `compass suggest-verdict --tests-delta N [--regressions N] [--gap-closed]`
//!   prints `{"suggested":"forward"}` (JSON, stdout);
//! * `compass outcome --verdict forward|unchanged|backward --evidence STR`
//!   (`--evidence` repeatable, must be non-empty).
//!
//! INTERFACE ASSUMPTIONS:
//! * fde calls `suggest-verdict` first with `--regressions 0` and
//!   `--tests-delta` = the number of GREEN requirements (the design's "観測事実:
//!   GREEN 要件数・regressions 0"), then `outcome --verdict <suggested>` with the
//!   `suggested` value parsed from that JSON;
//! * the joined `--evidence` text names every GREEN requirement id and its cmd;
//! * any compass failure (absent binary, non-zero, unparseable suggestion) ->
//!   `intake done` exits 2 with the reason on stderr (never swallowed), and
//!   `outcome` is not called with a guessed verdict;
//! * `backlog done` happens before the compass call (the existing order), so a
//!   compass failure leaves the task done and says so is not asserted here.
//!
//! NOT proven here: that `forward` means the goal actually got closer (this is a
//! machine default; an LLM may override in the skill).

mod common;
mod stage3_p8_support;
mod stage4_support;

use common::{code, show, stderr};
use stage4_support::{
    add_stub, intake_done, intaken_tagged, red_only, red_then_green, script_stub, stub_calls,
    stub_calls_of,
};

fn flag_value(argv: &[String], flag: &str) -> Vec<String> {
    argv.windows(2)
        .filter(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .collect()
}

fn tagged_compass() -> (common::Engagement, stage3_p8_support::Stub) {
    let (e, s) = intaken_tagged(&[("R1", "first"), ("R2", "second")], Some("[\"compass\"]"));
    add_stub(&s, "compass");
    script_stub(
        &s,
        "compass",
        "suggest-verdict",
        "{\"suggested\":\"forward\"}\n",
        "",
        0,
    );
    (e, s)
}

#[test]
fn report_zero_with_compass_tag_records_outcome_with_fde_facts() {
    let (e, s) = tagged_compass();
    let c1 = red_then_green(&e, "R1");
    let c2 = red_then_green(&e, "R2");
    assert_eq!(code(&e.fde(&["report"])), Some(0), "fixture: report is 0");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(0), "{}", show(&out));

    let sv = stub_calls_of(&s, "compass", "suggest-verdict");
    assert_eq!(
        sv.len(),
        1,
        "one suggest-verdict: {:?}",
        stub_calls(&s, "compass")
    );
    assert_eq!(flag_value(&sv[0], "--regressions"), ["0"], "{:?}", sv[0]);
    assert_eq!(flag_value(&sv[0], "--tests-delta"), ["2"], "{:?}", sv[0]);

    let oc = stub_calls_of(&s, "compass", "outcome");
    assert_eq!(
        oc.len(),
        1,
        "exactly one outcome: {:?}",
        stub_calls(&s, "compass")
    );
    assert_eq!(flag_value(&oc[0], "--verdict"), ["forward"], "{:?}", oc[0]);
    let evidence = flag_value(&oc[0], "--evidence").join("\n");
    for needle in ["R1", "R2", c1.as_str(), c2.as_str()] {
        assert!(
            evidence.contains(needle),
            "evidence must name {needle:?}: {evidence}"
        );
    }
    // `--version` is harness_core::plugin_bin's PATH presence probe, made
    // before each resolve; it is not a compass subcommand call.
    let order: Vec<String> = stub_calls(&s, "compass")
        .into_iter()
        .map(|c| c[0].clone())
        .filter(|a| a != "--version")
        .collect();
    assert_eq!(
        order,
        ["suggest-verdict", "outcome"],
        "suggest before outcome"
    );
}

#[test]
fn compass_outcome_failure_is_exit_2_and_visible() {
    let (e, s) = tagged_compass();
    script_stub(
        &s,
        "compass",
        "outcome",
        "",
        "compass: no charter for this repo\n",
        1,
    );
    red_then_green(&e, "R1");
    red_then_green(&e, "R2");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    assert!(
        stderr(&out).contains("compass: no charter for this repo"),
        "compass stderr must be shown verbatim: {}",
        show(&out)
    );
    assert_eq!(
        stub_calls_of(&s, "compass", "outcome").len(),
        1,
        "outcome was attempted: {:?}",
        stub_calls(&s, "compass")
    );
}

#[test]
fn compass_binary_missing_is_exit_2() {
    let (e, s) = intaken_tagged(&[("R1", "first")], Some("[\"compass\"]"));
    // no compass stub: nothing named `compass` on PATH.
    red_then_green(&e, "R1");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    assert!(!stderr(&out).trim().is_empty(), "{}", show(&out));
}

#[test]
fn suggest_verdict_failure_never_guesses_a_verdict() {
    for (out_text, rc) in [
        ("", 1),
        ("not json at all\n", 0),
        ("{\"suggested\":\"sideways\"}\n", 0),
    ] {
        let (e, s) = tagged_compass();
        script_stub(
            &s,
            "compass",
            "suggest-verdict",
            out_text,
            "suggest broke\n",
            rc,
        );
        red_then_green(&e, "R1");
        red_then_green(&e, "R2");
        let out = intake_done(&e, &s);
        assert_eq!(
            code(&out),
            Some(2),
            "suggest ({out_text:?}, rc {rc}): {}",
            show(&out)
        );
        assert!(
            stub_calls_of(&s, "compass", "outcome").is_empty(),
            "suggest ({out_text:?}, rc {rc}): outcome must not be recorded with a guessed verdict: {:?}",
            stub_calls(&s, "compass")
        );
    }
}

#[test]
fn no_compass_tag_or_report_nonzero_do_not_call_compass() {
    for tags in ["[]", "[\"scout\"]", "[\"hyp:abc\"]"] {
        let (e, s) = intaken_tagged(&[("R1", "first")], Some(tags));
        add_stub(&s, "compass");
        add_stub(&s, "hypothesis");
        red_then_green(&e, "R1");
        let out = intake_done(&e, &s);
        assert_eq!(code(&out), Some(0), "tags {tags}: {}", show(&out));
        assert!(
            stub_calls(&s, "compass").is_empty(),
            "tags {tags}: compass must not be called: {:?}",
            stub_calls(&s, "compass")
        );
    }
    let (e, s) = tagged_compass();
    red_only(&e, "R1");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(1), "{}", show(&out));
    assert!(
        stub_calls(&s, "compass").is_empty(),
        "report != 0: compass must not be called: {:?}",
        stub_calls(&s, "compass")
    );
}
