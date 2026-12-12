// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Spec fde-delegate-all R5 (A12, A25, A30): before a delegated push grant is
//! written, `fde push-grant --delegated` records a review entry with
//! `overwatch record-finding` (source fde-push, finding-id = sha, verdict
//! unverified) from the pushing repo's main worktree, and requires
//! `recorded == true` in overwatch's stdout JSON. Anything else -> exit 2 and NO
//! grant file. The exit code alone is not trusted (rollback_cli.rs:127-134 exits
//! 0 with recorded:false).
//!
//! Run: `cargo build -p overwatch && cargo test -p fde --features test-grant-dir --test push_delegate_review`.
#![cfg(feature = "test-grant-dir")]

mod push_delegate_r56_support;
use push_delegate_r56_support::*;
use std::path::PathBuf;
use std::process::Command;

fn arg_after(argv: &[String], flag: &str) -> String {
    let i = argv
        .iter()
        .position(|a| a == flag)
        .unwrap_or_else(|| panic!("overwatch argv lacks {flag}: {argv:?}"));
    argv.get(i + 1)
        .unwrap_or_else(|| panic!("{flag} has no value: {argv:?}"))
        .clone()
}

fn delegated_fx() -> Fx {
    fixture(Some(&remotes_toml("")))
}

#[test]
fn recorded_true_records_the_entry_then_writes_the_grant() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(fx.grant_files().len(), 1, "exactly one grant: {}", text(&o));

    let argv = fx.ow_argv();
    assert!(argv.contains(&"record-finding".to_string()), "{argv:?}");
    assert_eq!(arg_after(&argv, "--source"), "fde-push");
    assert_eq!(arg_after(&argv, "--finding-id"), fx.sha);
    assert_eq!(arg_after(&argv, "--verdict"), "unverified");

    let summary = arg_after(&argv, "--summary");
    let rationale = arg_after(&argv, "--rationale");
    let vsha = fx.verdict_sha256();
    for (name, body) in [("summary", &summary), ("rationale", &rationale)] {
        for needle in [
            URL,
            REF,
            fx.sha.as_str(),
            "author-agent",
            "verifier-agent",
            vsha.as_str(),
            "verifier identity self-declared",
            "A20",
            "within 60 minutes",
        ] {
            assert!(body.contains(needle), "{name} lacks {needle:?}: {body}");
        }
    }

    // The call runs from the pushing repo's main worktree.
    let cwd = fx.ow_log("cwd.log");
    assert_eq!(
        PathBuf::from(cwd.trim()),
        fx.main_worktree(),
        "overwatch cwd must be the main worktree"
    );
    // The record exists before the grant file does.
    assert_eq!(
        fx.ow_log("grant_present.log").trim(),
        "no",
        "no grant may exist when record-finding runs"
    );
}

fn assert_refused_no_grant(fx: &Fx, o: &std::process::Output, why: &str) {
    assert_eq!(o.status.code(), Some(2), "{why}: {}", text(o));
    assert!(
        fx.grant_files().is_empty(),
        "{why}: a grant was written: {:?}",
        fx.grant_files()
    );
}

/// Control inside each refusal test: the same fixture with a fake that says
/// recorded:true DOES grant, so the refusal is caused by the overwatch answer.
fn control_grants(fx: &Fx) {
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_eq!(o.status.code(), Some(0), "control: {}", text(&o));
    assert_eq!(fx.grant_files().len(), 1, "control must grant");
}

#[test]
fn recorded_false_with_exit_zero_is_exit_2_no_grant() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("{\"recorded\":false}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_refused_no_grant(&fx, &o, "recorded:false");
    control_grants(&fx);
}

#[test]
fn empty_object_missing_recorded_key_is_exit_2_no_grant() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("{}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_refused_no_grant(&fx, &o, "{}");
    control_grants(&fx);
}

#[test]
fn non_json_output_is_exit_2_no_grant() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("recorded", 0);
    let o = fx.push_grant(&[&bin]);
    assert_refused_no_grant(&fx, &o, "non-JSON");
    control_grants(&fx);
}

#[test]
fn recorded_as_string_true_is_not_true() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("{\"recorded\":\"true\"}", 0);
    let o = fx.push_grant(&[&bin]);
    assert_refused_no_grant(&fx, &o, "recorded:\"true\" (string)");
    control_grants(&fx);
}

#[test]
fn non_zero_exit_even_with_recorded_true_is_exit_2_no_grant() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("{\"recorded\":true}", 1);
    let o = fx.push_grant(&[&bin]);
    assert_refused_no_grant(&fx, &o, "overwatch exit 1");
    control_grants(&fx);
}

#[test]
fn overwatch_absent_is_exit_2_no_grant() {
    let fx = delegated_fx();
    let empty = fx.aux.path().join("emptybin");
    std::fs::create_dir_all(&empty).unwrap();
    let o = fx.push_grant(&[&empty]);
    assert_refused_no_grant(&fx, &o, "overwatch absent");
    control_grants(&fx);
}

/// A30: the REAL overwatch binary (built by the cmd's `cargo build -p overwatch`)
/// stores the entry under a temp HOME; `review-queue --json` from the same main
/// worktree lists it. A missing binary FAILS (never skips).
#[test]
fn real_overwatch_review_queue_lists_the_entry() {
    let fx = delegated_fx();
    let fde = PathBuf::from(env!("CARGO_BIN_EXE_fde"));
    let dir = fde.parent().unwrap().to_path_buf();
    let ow = dir.join("overwatch");
    assert!(
        ow.is_file(),
        "real overwatch binary missing at {ow:?}: run `cargo build -p overwatch` first (A30: fail, never skip)"
    );
    let o = fx.push_grant(&[&dir]);
    assert_eq!(o.status.code(), Some(0), "{}", text(&o));
    assert_eq!(fx.grant_files().len(), 1, "{}", text(&o));

    let q = Command::new(&ow)
        .args(["review-queue", "--json"])
        .current_dir(fx.repo.path())
        .env("HOME", fx.home.path())
        .env_remove("HARNESS_SANDBOX_HOME")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&q.stdout).to_string();
    assert_eq!(q.status.code(), Some(0), "{}", text(&q));
    let v: serde_json::Value =
        serde_json::from_str(&out).unwrap_or_else(|e| panic!("review-queue not JSON: {e}: {out}"));
    let flat = v.to_string();
    assert!(
        flat.contains(&fx.sha),
        "queue lacks finding-id {}: {out}",
        fx.sha
    );
    assert!(
        flat.contains("fde-push"),
        "queue lacks source fde-push: {out}"
    );
}

/// P4 (fail-open): `postreview::record_on_push_grant` answered `Ok(false)` when
/// the repo's target resolution was Undetermined and the grant was written
/// without a recorded entry. Undeterminable must be exit 2 and NO grant
/// (CLAUDE.md section 3). Running from inside `.git` keeps every git check of
/// `push-grant` answerable (rev-parse, common dir) while
/// `git rev-parse --show-toplevel` (target resolution) refuses there.
#[test]
fn undeterminable_target_resolution_is_exit_2_no_grant() {
    let fx = delegated_fx();
    let bin = fx.fake_overwatch("{\"recorded\":true}", 0);
    let dot_git = fx.repo.path().join(".git");
    let o = fx.push_grant_in(&[&bin], &dot_git);
    assert_eq!(
        o.status.code(),
        Some(2),
        "undeterminable target resolution must refuse: {}",
        text(&o)
    );
    assert!(
        fx.grant_files().is_empty(),
        "a grant was written without a recorded entry: {:?}",
        fx.grant_files()
    );
    // Control: the same fixture run from the worktree root grants.
    control_grants(&fx);
}
