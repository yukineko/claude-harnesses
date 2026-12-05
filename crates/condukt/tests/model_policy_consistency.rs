// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! condukt follows `harness_core::model_policy`: a sonnet implementer is
//! never model-escalated (replan, then escalate_to_user at replan_count 1),
//! only a below-sonnet worker (haiku) is escalated; the verifier paired with a
//! sonnet worker is always opus. Driven through the real `condukt` binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

fn unique_dir(tag: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "condukt-model-policy-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_condukt(dir: &Path, home: &Path, args: &[&str]) -> (i32, String, String) {
    let out = harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_condukt")))
        .args(args)
        .current_dir(dir)
        .env("HOME", home)
        .env_remove("LESSONS_STORE_DIR")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("condukt spawns");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// An ordinary assertion failure (not a scope mismatch).
const REASON: &str = "assertion `left == right` failed\n  left: 4\n right: 5";

fn handoff_output(tag: &str, model_tier: &str, replan_count: usize) -> (serde_json::Value, String) {
    let dir = unique_dir(tag);
    let home = unique_dir(&format!("{tag}-home"));
    let input = serde_json::json!({
        "reason": REASON,
        "failed_tests": "test_foo::test_bar",
        "diff": "diff --git a/x b/x",
        "model_tier": model_tier,
        "done_criteria": "foo returns 5",
        "task_summary": "implement foo",
        "replan_count": replan_count,
    })
    .to_string();
    let path = dir.join("handoff-input.json");
    std::fs::write(&path, input).unwrap();
    let (code, stdout, stderr) = run_condukt(
        &dir,
        &home,
        &["replan", "handoff", "--file", path.to_str().unwrap()],
    );
    assert_eq!(
        code, 0,
        "handoff must exit 0\nstdout: {stdout}\nstderr: {stderr}"
    );
    let v: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    (v, stdout)
}

fn directive(tag: &str, model_tier: &str, replan_count: usize) -> String {
    let (v, _) = handoff_output(tag, model_tier, replan_count);
    v["directive"].as_str().unwrap_or("<missing>").to_string()
}

#[test]
fn sonnet_implementer_failure_replans_not_escalates() {
    for tier in ["sonnet", "claude-sonnet-4-5"] {
        assert_eq!(directive("rp0", tier, 0), "replan", "tier {tier}");
    }
}

#[test]
fn sonnet_implementer_after_one_replan_escalates_to_user() {
    for tier in ["sonnet", "claude-sonnet-4-5"] {
        assert_eq!(directive("rp1", tier, 1), "escalate_to_user", "tier {tier}");
    }
}

#[test]
fn haiku_worker_is_still_model_escalated() {
    assert_eq!(directive("haiku", "haiku", 0), "escalate_model");
}

#[test]
fn verifier_for_sonnet_worker_is_opus() {
    let dir = unique_dir("vm");
    let home = unique_dir("vm-home");
    for extra in [&[][..], &["--suggested", "haiku"][..]] {
        let mut args = vec!["state", "verifier-model", "--worker", "sonnet"];
        args.extend_from_slice(extra);
        let (code, stdout, stderr) = run_condukt(&dir, &home, &args);
        assert_eq!(code, 0, "exit 0 for {extra:?}: {stderr}");
        assert_eq!(stdout.trim(), "opus", "verifier for {extra:?}");
    }
}

/// User ruling 2026-12-06: an unknown / empty / whitespace implementer tier
/// follows the table (Ceiling -> replan (cap 1) -> escalate_to_user); it is
/// never model-escalated.
const UNKNOWN_TIERS: [&str; 4] = ["", "   ", "gpt-9", "xsonnetx"];

#[test]
fn unknown_tier_failure_replans_not_escalates() {
    for tier in UNKNOWN_TIERS {
        assert_eq!(directive("unk0", tier, 0), "replan", "tier {tier:?}");
    }
}

#[test]
fn unknown_tier_after_one_replan_escalates_to_user() {
    for tier in UNKNOWN_TIERS {
        assert_eq!(
            directive("unk1", tier, 1),
            "escalate_to_user",
            "tier {tier:?}"
        );
    }
}

#[test]
fn sonnet_replan_output_cites_the_2026_12_06_ruling() {
    // The classification reason is exposed to callers inside the handoff
    // instruction text (replan.rs: class_reason).
    let (v, stdout) = handoff_output("cite", "sonnet", 0);
    assert_eq!(v["directive"], "replan", "precondition: {stdout}");
    assert!(
        stdout.contains("2026-12-06"),
        "handoff output must cite the 2026-12-06 ruling: {stdout}"
    );
}
