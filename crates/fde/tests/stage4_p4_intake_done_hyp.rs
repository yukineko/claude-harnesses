// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 4 (docs/DESIGN-fde-stage4-sources.md): `fde intake done` on a
//! claimed task tagged `hyp:<id>` moves that hypothesis to awaiting-measurement
//! ONLY. Build != validate: `hypothesis validate` / `reject` are never called.
//!
//! Stubs: `backlog` (stage3 support) and `hypothesis` (stage4 support) on PATH,
//! argv logged. FDE_STATE_DIR temp dirs; HOME is a temp dir.
//!
//! INTERFACE ASSUMPTIONS:
//! * the call is `hypothesis await-measurement <id> ...` (design: `--run <run>`;
//!   the run value is not fixed here, so only argv[1] = the id is pinned);
//! * a hypothesis failure after `backlog done` succeeded -> `intake done` exits 2
//!   and stderr carries the hypothesis stderr verbatim AND names the already-done
//!   backlog task (the design: "backlog done 済みの事実も併記");
//! * tags unreadable (the recorded link has no `tags` key, like a link written
//!   before piece 3) -> no hypothesis call, and the output says `undetermined`
//!   (same word piece 3 uses). Exit code for that case is not pinned.
//!
//! NOT proven here: that the hypothesis was actually shipped (that fact lives in
//! fde's evidence), or that `hyp:<id>` names a real hypothesis.

mod common;
mod stage3_p8_support;
mod stage4_support;

use common::{code, show, snapshot_files, stderr};
use stage3_p8_support::TASK;
use stage4_support::{
    add_stub, intake_done, intaken_tagged, red_only, red_then_green, script_stub, stub_calls,
    stub_calls_of,
};

const HYP: &str = "hyp-7f3a";

fn tagged_hyp() -> (common::Engagement, stage3_p8_support::Stub) {
    let (e, s) = intaken_tagged(&[("R1", "first")], Some(&format!("[\"hyp:{HYP}\"]")));
    add_stub(&s, "hypothesis");
    (e, s)
}

fn assert_never_decided(s: &stage3_p8_support::Stub) {
    for sub in ["validate", "reject"] {
        assert!(
            stub_calls_of(s, "hypothesis", sub).is_empty(),
            "`hypothesis {sub}` must never be called by intake done: {:?}",
            stub_calls(s, "hypothesis")
        );
    }
}

#[test]
fn report_zero_with_hyp_tag_awaits_measurement_once_and_never_validates() {
    let (e, s) = tagged_hyp();
    red_then_green(&e, "R1");
    assert_eq!(code(&e.fde(&["report"])), Some(0), "fixture: report is 0");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let aw = stub_calls_of(&s, "hypothesis", "await-measurement");
    assert_eq!(
        aw.len(),
        1,
        "exactly one await-measurement: {:?}",
        stub_calls(&s, "hypothesis")
    );
    assert_eq!(aw[0].get(1).map(String::as_str), Some(HYP), "{:?}", aw[0]);
    assert_never_decided(&s);
    assert_eq!(
        s.calls_of("done").len(),
        1,
        "backlog done still called once"
    );
}

#[test]
fn report_nonzero_does_not_touch_hypothesis() {
    let (e, s) = tagged_hyp();
    red_only(&e, "R1");
    assert_ne!(
        code(&e.fde(&["report"])),
        Some(0),
        "fixture: report is not 0"
    );
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(1), "{}", show(&out));
    assert!(
        stub_calls(&s, "hypothesis").is_empty(),
        "no hypothesis call when report != 0: {:?}",
        stub_calls(&s, "hypothesis")
    );
}

#[test]
fn hypothesis_failure_is_exit_2_verbatim_and_names_the_done_task() {
    let (e, s) = tagged_hyp();
    script_stub(
        &s,
        "hypothesis",
        "await-measurement",
        "",
        "hypothesis not found: hyp-7f3a\n",
        1,
    );
    red_then_green(&e, "R1");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    let err = stderr(&out);
    assert!(
        err.contains("hypothesis not found: hyp-7f3a"),
        "the hypothesis reason must be shown verbatim: {}",
        show(&out)
    );
    assert!(
        err.contains(TASK),
        "must also say the backlog task {TASK} was already marked done: {}",
        show(&out)
    );
    assert_eq!(s.calls_of("done").len(), 1, "backlog done happened first");
    assert_never_decided(&s);
}

#[test]
fn hypothesis_binary_missing_is_exit_2() {
    let (e, s) = intaken_tagged(&[("R1", "first")], Some(&format!("[\"hyp:{HYP}\"]")));
    // no hypothesis stub installed: nothing named `hypothesis` on PATH.
    red_then_green(&e, "R1");
    let out = intake_done(&e, &s);
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    assert!(!stderr(&out).trim().is_empty(), "{}", show(&out));
}

#[test]
fn no_tags_or_other_tags_do_not_call_hypothesis() {
    for tags in ["[]", "[\"scout\"]", "[\"compass\"]"] {
        let (e, s) = intaken_tagged(&[("R1", "first")], Some(tags));
        add_stub(&s, "hypothesis");
        if tags.contains("compass") {
            // A `compass` tag routes to the compass sink (piece 5), which is
            // fail-closed on an absent compass binary; give it a working stub
            // so this test isolates the hypothesis sink.
            add_stub(&s, "compass");
            script_stub(
                &s,
                "compass",
                "suggest-verdict",
                "{\"suggested\":\"forward\"}\n",
                "",
                0,
            );
        }
        red_then_green(&e, "R1");
        let out = intake_done(&e, &s);
        assert_eq!(code(&out), Some(0), "tags {tags}: {}", show(&out));
        assert!(
            stub_calls(&s, "hypothesis").is_empty(),
            "tags {tags}: hypothesis must not be called: {:?}",
            stub_calls(&s, "hypothesis")
        );
    }
}

#[test]
fn undetermined_tags_call_no_hypothesis_and_are_reported() {
    let (e, s) = tagged_hyp();
    // Make the recorded tags unreadable: drop the key from the link file.
    let snap = snapshot_files(&e.state.path);
    let (path, bytes) = snap
        .iter()
        .find(|(p, _)| p.file_name().is_some_and(|n| n == "intake.json"))
        .expect("intake.json exists after intake");
    let mut v: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    assert!(
        v.as_object_mut().unwrap().remove("tags").is_some(),
        "fixture: piece 3 records tags in intake.json"
    );
    std::fs::write(
        e.state.path.join(path),
        serde_json::to_vec_pretty(&v).unwrap(),
    )
    .unwrap();
    red_then_green(&e, "R1");
    let out = intake_done(&e, &s);
    assert!(
        stub_calls(&s, "hypothesis").is_empty(),
        "undetermined tags must not guess a hypothesis: {:?}",
        stub_calls(&s, "hypothesis")
    );
    let all = format!("{}{}", stderr(&out), String::from_utf8_lossy(&out.stdout)).to_lowercase();
    // Origin (fde-t9) words the indeterminacy "cannot be determined"
    // (intake/writeback.rs; pinned by t9_r2_intake_done_hyp.rs
    // tags_undetermined_is_exit_2_and_backlog_done_not_called). The requirement
    // is: refuse non-zero, never treat unknown tags as empty, say so visibly.
    assert_eq!(code(&out), Some(2), "{}", show(&out));
    assert!(
        all.contains("undetermined") || all.contains("cannot be determined"),
        "unreadable tags must be reported as undetermined: {}",
        show(&out)
    );
}
