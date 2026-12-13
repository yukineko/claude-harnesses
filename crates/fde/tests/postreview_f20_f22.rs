// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED tests for the 2026-12-13 rulings F22 and F20 on the completion review
//! entry (spec fde-delegate-all R8).
//! Run: `cargo test -p fde --features test-grant-dir --test postreview_f20_f22`.
//!
//! Written by the test author, not the implementer (CLAUDE.md section 2(a)).
//!
//! Contracts:
//!
//! * F22 (exit 2): when `fde report` would exit 0 but recording the entry
//!   fails (fake overwatch exit 1 / `recorded:false` / `{}` / non-JSON), the
//!   report exits 2 (undeterminable), not 0.
//! * F20(b) (epoch key): the idempotence key is spec fingerprint + ratification
//!   epoch. Re-ratifying the SAME spec bytes at another HEAD starts a new
//!   evidence epoch (change.rs: same bytes at another HEAD discards
//!   everything); a second completion in it records a second entry. Within one
//!   epoch it stays one entry.
//! * F20(a) (stopped run): chosen trigger = `fde report` on a ratified delegated
//!   target that stops with an undetermined item (a RED record of R2 whose
//!   `exit_code` is not a number; the fixture of undetermined_continues.rs).
//!   Observable: report exits non-zero (never 0) and the fake overwatch saw
//!   exactly one `--source fde-deliver` record-finding whose summary + rationale
//!   mark it stopped (`stopped`), and names `undetermined` and `R2`. `fde run
//!   next` has no halt phase (evidence/next.rs: begin|ratify|red|green|report|
//!   deliver), so report is the only observable halt point.

mod common;
mod deliver_support;

use std::fs;
use std::process::Output;

use common::{code, show, TempPlace};
use deliver_support::*;
use serde_json::{json, Value};

fn complete() -> Fx {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fx
}

fn report_with(fx: &Fx, ow: &FakeOverwatch) -> Output {
    fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())])
}

/// Re-ratify the SAME spec bytes at a new HEAD (a new evidence epoch).
fn reratify_same_bytes_at_new_head(fx: &Fx) {
    fx.commit_empty("move HEAD for a new ratification epoch");
    let keep = TempPlace::new("fde-f20-verdict-");
    let v = json!({
        "decision": "ratify", "author": "model-author-x", "verifier": "model-verifier-y",
        "rationale": "all findings resolved; assumptions reversible",
        "findings": [
          {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED", "resolution": "fixed"},
          {"id": "F2", "claim": "c2", "evidence_quote": "q2", "status": "REFUTED", "refutation_evidence": "e"}
        ]
    });
    let p = keep.path.join("verdict.json");
    fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    let out = fx.fde(&["ratify", "--delegated", "--verdict", p.to_str().unwrap()]);
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
}

#[test]
fn f22_report_exits_2_when_the_entry_cannot_be_recorded() {
    for (mode, what) in [
        (OwMode::NotRecorded, "recorded:false"),
        (OwMode::EmptyObject, "{} (no recorded key)"),
        (OwMode::NotJson, "non-JSON stdout"),
        (OwMode::Exit1, "exit 1"),
    ] {
        let fx = complete();
        let ow = FakeOverwatch::new(mode);
        let r = report_with(&fx, &ow);
        assert_eq!(
            code(&r),
            Some(2),
            "{what}: report would be 0 but the entry is NOT recorded: exit 2, not 0: {}",
            show(&r)
        );
    }
}

#[test]
fn control_report_exits_0_and_records_one_entry_when_recording_succeeds() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r = report_with(&fx, &ow);
    assert_eq!(code(&r), Some(0), "report 0: {}", show(&r));
    assert_eq!(ow.entries("fde-deliver").len(), 1, "one entry");
    let r2 = report_with(&fx, &ow);
    assert_eq!(code(&r2), Some(0), "second report 0: {}", show(&r2));
    assert_eq!(
        ow.entries("fde-deliver").len(),
        1,
        "same epoch: still one entry (idempotent)"
    );
}

#[test]
fn f20b_a_second_completion_in_a_new_epoch_records_a_second_entry() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    assert_eq!(
        code(&report_with(&fx, &ow)),
        Some(0),
        "premise: first report"
    );
    assert_eq!(ow.entries("fde-deliver").len(), 1, "premise: first entry");
    let fp_before = fx.spec_fp();

    reratify_same_bytes_at_new_head(&fx);
    assert_eq!(fx.spec_fp(), fp_before, "premise: same spec bytes");
    let rat: Value = fx.ratification();
    assert!(rat["head"].is_string(), "premise: ratification has a head");
    fx.complete();
    let r = report_with(&fx, &ow);
    assert_eq!(
        code(&r),
        Some(0),
        "second completion report 0: {}",
        show(&r)
    );
    assert_eq!(
        ow.entries("fde-deliver").len(),
        2,
        "fingerprint + epoch is the key: the new epoch records a second entry"
    );
}

#[test]
fn f20a_a_halted_run_with_an_undetermined_item_leaves_a_stopped_entry() {
    let fx = Fx::delegated(&std_spec());
    fx.append(&[
        red("R1", "cmd one"),
        green("R1", "cmd one"),
        red("R2", "cmd two"),
    ]);
    let mut l = fx.read_ledger();
    let last = l["records"].as_array_mut().unwrap().last_mut().unwrap();
    assert_eq!(last["req"], "R2", "premise: the garbled record is R2's");
    last["exit_code"] = Value::String("oops".into());
    fx.write_ledger(&l);

    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r = report_with(&fx, &ow);
    assert_ne!(
        code(&r),
        Some(0),
        "premise: the run halts, never 0: {}",
        show(&r)
    );
    let es = ow.entries("fde-deliver");
    assert_eq!(es.len(), 1, "a stopped run leaves one review entry");
    let t = es[0].text().to_lowercase();
    assert!(t.contains("stopped"), "the entry is marked stopped: {t}");
    assert!(t.contains("undetermined"), "names undetermined: {t}");
    assert!(t.contains("r2"), "names the item R2: {t}");
}
