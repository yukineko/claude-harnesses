// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R8 of spec fde-delegate-all (first half): the completion review entry.
//! Run: `cargo test -p fde --features test-grant-dir --test postreview_entry`.
//!
//! Written by the test author, not the implementer (CLAUDE.md §2(a)).
//!
//! The entry (`overwatch record-finding`, source `fde-deliver`, finding-id =
//! the spec fingerprint) is recorded at the FIRST of `fde report` reaching
//! exit 0, or a delegated push-grant for that repo; once per fingerprint. A
//! recording failure is exit 2 for deliver / push-grant with nothing written.
//!
//! Fixture: `deliver_support::Fx::delegated`, ledger written directly, a
//! recording fake `overwatch` on a controlled PATH. The account home is a
//! temp dir through the `test-grant-dir` seam (`FDE_TEST_GRANT_HOME`).
//!
//! Not asserted here: that the real overwatch binary accepts the argv (R5's
//! real-binary test, push_delegate_review.rs); the exact wording of the
//! summary beyond the facts named in the spec (assumptions, verifier
//! findings, rationale, `prose-only`).

mod common;
mod deliver_support;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use common::{code, show, stdout, TempPlace};
use deliver_support::*;
use serde_json::{json, Value};

const URL: &str = "https://example.invalid/org/repo.git";
const REF: &str = "refs/heads/main";

fn complete() -> Fx {
    let fx = Fx::delegated(&std_spec());
    fx.complete();
    fx
}

fn report_with(fx: &Fx, ow: &FakeOverwatch) -> Output {
    fx.run(&fx.root, &["report"], &[("PATH", &ow.path_env())])
}

fn deliver_with_ow(fx: &Fx, ow: &FakeOverwatch, out: &Path) -> Output {
    fx.deliver_with(&fx.root, &[], out, &[("PATH", &ow.path_env())])
}

/// A temp account home holding `.fde/push.toml` with `remotes = [URL]` (the
/// one-time human act of R4c, done here directly).
fn account_home() -> TempPlace {
    let h = TempPlace::new("fde-home-");
    fs::create_dir_all(h.path.join(".fde")).unwrap();
    fs::write(
        h.path.join(".fde").join("push.toml"),
        format!("remotes = [\"{URL}\"]\n"),
    )
    .unwrap();
    h
}

fn write_verdict(dir: &Path, sha: &str) -> PathBuf {
    let v: Value = json!({
        "decision": "push", "author": "model-author-x", "verifier": "model-verifier-y",
        "remote_url": URL, "ref": REF, "sha": sha,
        "rationale": "reviewed",
        "findings": [
          {"id": "F1", "claim": "c", "evidence_quote": "q", "status": "CONFIRMED", "resolution": "fixed"}
        ]
    });
    let p = dir.join("push-verdict.json");
    fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
    p
}

fn push_grant(fx: &Fx, home: &Path, verdict: &Path, ow_path: &str) -> Output {
    let sha = fx.head();
    // Fixture setup only (no assertion): R2 requires a configured remote and a
    // remote-tracking ref that the pushed sha fast-forwards (here: equal).
    for args in [
        vec!["config", "remote.origin.url", URL],
        vec!["update-ref", "refs/remotes/origin/main", sha.as_str()],
    ] {
        let st = std::process::Command::new("git")
            .args(&args)
            .current_dir(&fx.root)
            .status()
            .unwrap();
        assert!(st.success(), "fixture git {args:?}");
    }
    fx.run(
        &fx.root,
        &[
            "push-grant",
            "--delegated",
            "--verdict",
            verdict.to_str().unwrap(),
            URL,
            REF,
            &sha,
        ],
        &[
            ("FDE_TEST_GRANT_HOME", home.to_str().unwrap()),
            ("PATH", ow_path),
        ],
    )
}

fn grant_files(home: &Path) -> Vec<PathBuf> {
    let d = home.join(".fde").join("push-grants");
    match fs::read_dir(&d) {
        Ok(rd) => rd.map(|e| e.unwrap().path()).collect(),
        Err(_) => Vec::new(),
    }
}

// ------------------------------------------------------------------ report

#[test]
fn the_first_report_exit_0_records_exactly_one_fde_deliver_entry_with_the_mapped_fields() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let r = report_with(&fx, &ow);
    assert_eq!(code(&r), Some(0), "report 0: {}", show(&r));
    let es = ow.entries("fde-deliver");
    assert_eq!(
        es.len(),
        1,
        "exactly one fde-deliver entry: {} calls",
        ow.calls().len()
    );
    let e = &es[0];
    assert_eq!(e.args.first().map(String::as_str), Some("record-finding"));
    assert_eq!(
        e.flag("--finding-id").as_deref(),
        Some(fx.spec_fp().as_str()),
        "finding-id is the spec fingerprint"
    );
    assert_eq!(e.flag("--verdict").as_deref(), Some("unverified"));
    let t = e.text();
    for want in [
        "all findings resolved; assumptions reversible",
        "F1",
        "prose-only",
    ] {
        assert!(t.contains(want), "entry text names {want:?}: {t}");
    }
    assert_eq!(
        PathBuf::from(&e.cwd).canonicalize().unwrap(),
        main_worktree_of(&fx),
        "the call runs from the repo's main worktree"
    );
}

#[test]
fn the_entry_is_recorded_once_per_fingerprint_not_again_by_later_report_or_deliver() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    assert_eq!(code(&report_with(&fx, &ow)), Some(0));
    assert_eq!(code(&report_with(&fx, &ow)), Some(0));
    let od = out_dir();
    let o = deliver_with_ow(&fx, &ow, &od.path);
    assert_ok_three(&o, &od.path);
    assert_eq!(
        ow.entries("fde-deliver").len(),
        1,
        "no duplicate at the second report or at deliver"
    );
}

#[test]
fn deliver_without_an_earlier_report_still_has_the_entry_recorded() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let od = out_dir();
    let o = deliver_with_ow(&fx, &ow, &od.path);
    assert_ok_three(&o, &od.path);
    assert_eq!(
        ow.entries("fde-deliver").len(),
        1,
        "deliver reaches report exit 0 itself: one entry"
    );
}

#[test]
fn a_failed_recording_refuses_deliver_with_exit_2_and_writes_nothing() {
    for (mode, what) in [
        (OwMode::NotRecorded, "recorded:false"),
        (OwMode::EmptyObject, "{} (no recorded key)"),
        (OwMode::NotJson, "non-JSON stdout"),
        (OwMode::Exit1, "exit 1"),
    ] {
        let fx = complete();
        let ow = FakeOverwatch::new(mode);
        let od = out_dir();
        let o = deliver_with_ow(&fx, &ow, &od.path);
        assert_eq!(code(&o), Some(2), "{what}: deliver exit 2: {}", show(&o));
        assert_empty_dir(&od.path, what);
    }
}

#[test]
fn overwatch_absent_refuses_deliver_with_exit_2_and_writes_nothing() {
    let fx = complete();
    let (_keep, path) = path_without_overwatch();
    assert!(
        !overwatch_visible_on(&path),
        "premise: no overwatch on the controlled PATH {path}"
    );
    let od = out_dir();
    let o = fx.deliver_with(&fx.root, &[], &od.path, &[("PATH", &path)]);
    assert_eq!(code(&o), Some(2), "deliver exit 2: {}", show(&o));
    assert_empty_dir(&od.path, "overwatch absent");
}

#[test]
fn a_failed_recording_is_retried_not_remembered_as_done() {
    let fx = complete();
    let bad = FakeOverwatch::new(OwMode::NotRecorded);
    let od = out_dir();
    let o = deliver_with_ow(&fx, &bad, &od.path);
    assert_eq!(code(&o), Some(2), "premise: refused: {}", show(&o));
    let good = FakeOverwatch::new(OwMode::Recorded);
    let od2 = out_dir();
    let o2 = deliver_with_ow(&fx, &good, &od2.path);
    assert_ok_three(&o2, &od2.path);
    assert_eq!(
        good.entries("fde-deliver").len(),
        1,
        "the failed attempt did not count as the recorded entry"
    );
}

// ------------------------------------------------------------- push-grant

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn a_delegated_push_grant_before_any_report_exit_0_records_the_entry() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    let home = account_home();
    let vd = TempPlace::new("fde-verdict-push-");
    let v = write_verdict(&vd.path, &fx.head());
    // No `fde report` was ever run: the ledger was written directly.
    let o = push_grant(&fx, &home.path, &v, &ow.path_env());
    assert_eq!(code(&o), Some(0), "push-grant 0: {}", show(&o));
    assert_eq!(
        ow.entries("fde-deliver").len(),
        1,
        "the push-grant is the first trigger: one fde-deliver entry"
    );
    assert_eq!(grant_files(&home.path).len(), 1, "one grant file");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn a_push_grant_after_report_does_not_duplicate_the_entry() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    assert_eq!(code(&report_with(&fx, &ow)), Some(0));
    let home = account_home();
    let vd = TempPlace::new("fde-verdict-push-");
    let v = write_verdict(&vd.path, &fx.head());
    let o = push_grant(&fx, &home.path, &v, &ow.path_env());
    assert_eq!(code(&o), Some(0), "push-grant 0: {}", show(&o));
    assert_eq!(ow.entries("fde-deliver").len(), 1, "still exactly one");
}

#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir"
)]
fn a_failed_entry_recording_refuses_the_push_grant_with_exit_2_and_no_grant() {
    // Paired positive (an unknown subcommand also exits 2): the same call with
    // a working overwatch must grant.
    let ok = complete();
    let okow = FakeOverwatch::new(OwMode::Recorded);
    let okhome = account_home();
    let okvd = TempPlace::new("fde-verdict-push-");
    let okv = write_verdict(&okvd.path, &ok.head());
    let oo = push_grant(&ok, &okhome.path, &okv, &okow.path_env());
    assert_eq!(
        code(&oo),
        Some(0),
        "premise: push-grant with a working overwatch: {}",
        show(&oo)
    );
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::NotRecorded);
    let home = account_home();
    let vd = TempPlace::new("fde-verdict-push-");
    let v = write_verdict(&vd.path, &fx.head());
    let o = push_grant(&fx, &home.path, &v, &ow.path_env());
    assert_eq!(code(&o), Some(2), "push-grant 2: {}", show(&o));
    assert!(
        grant_files(&home.path).is_empty(),
        "no grant written: {:?}",
        grant_files(&home.path)
    );
}

// ------------------------------------------------------- run next / status

#[test]
fn run_next_on_a_complete_target_says_deliver_and_never_a_confirm_phase() {
    let fx = complete();
    let r = fx.fde(&["run", "next"]);
    assert_eq!(code(&r), Some(0), "run next 0: {}", show(&r));
    let v: Value = serde_json::from_str(stdout(&r).trim())
        .unwrap_or_else(|e| panic!("run next prints one JSON object ({e}): {}", show(&r)));
    assert_eq!(
        v["phase"],
        "deliver",
        "phase after report exit 0: {}",
        show(&r)
    );
    assert!(
        !stdout(&r).to_lowercase().contains("confirm"),
        "no phase waits for a human: {}",
        show(&r)
    );
}

#[test]
fn status_shows_the_review_entry_id_once_recorded() {
    let fx = complete();
    let ow = FakeOverwatch::new(OwMode::Recorded);
    assert_eq!(code(&report_with(&fx, &ow)), Some(0));
    let s = fx.fde(&["status"]);
    assert_eq!(code(&s), Some(0), "status 0: {}", show(&s));
    assert!(
        stdout(&s).contains(&fx.spec_fp()[..12]),
        "status shows the entry id (the spec fingerprint): {}",
        show(&s)
    );
}
