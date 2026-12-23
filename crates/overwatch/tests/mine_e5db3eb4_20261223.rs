// このファイルは丸ごと integration test なので unwrap/expect を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (want e5db3eb4): DESIGN-client-delivery C2 miner, `overwatch mine`.
//!
//! 「C2 採掘器（S3-O3）: verdict ログ＋既存ログ（blocks.jsonl・donegate log・
//! merge churn・gate_outcomes）から、誤検知候補（block → 人間の上書き）と
//! 見逃し候補（gate 通過 → fix/revert）を**ゲート・ルール単位に帰属**して抽出。」
//!
//! # Why overwatch is the home crate
//!
//! overwatch already reads these logs *by path* (src/gate_outcomes.rs reads
//! `~/.<gate>/state/log.jsonl`: `verdict` / `skip_consumed` lines, and the
//! derive-at-read-time, "undetermined lines are counted, never dropped" idiom,
//! `EXIT_UNDETERMINED`). harness-core only writes the logs (usage_log.rs:
//! `~/.harness/usage/YYYY-MM-DD.jsonl`, blocklog.rs: `blocks.jsonl`); it is a
//! build-time library with no CLI. fugu-router owns merge churn but has no
//! gate/rule notion. So the join (gate x rule x override x churn) lives in
//! overwatch, which already sits above all of them.
//!
//! # Pinned CLI
//!
//! `overwatch mine --logs DIR --json`, DIR layout (every path is a fixture; the
//! real ~/.harness etc. are never read when `--logs` is given):
//!
//! - `DIR/usage/*.jsonl`  verdict lines (harness-core usage_log schema):
//!   `{"v":1,"ts":RFC3339,"kind":"gate","name":GATE,"sub":null,
//!     "outcome":"allow|deny|ask|block","session":S,"rule":RULE?}`
//! - `DIR/blocks/blocks.jsonl`  blocklog records (`session_id`, `rule_id`,
//!   `decision`); read for attribution, a corrupt line is undetermined.
//! - `DIR/gates/<gate>/log.jsonl`  gate state log; a human override is the
//!   existing `{"event":"skip_consumed","session":S,"reason":..,"ts":..}`.
//! - `DIR/churn.jsonl`  merge churn export: `{"session":S,"kind":"fix|revert",
//!   "sha":..,"ts":..}` (fugu-router harvest knows fix/revert; the miner takes
//!   the export, it does not run git).
//!
//! JSON output:
//! `{"status":"ok|no_data|undetermined",
//!   "undetermined_lines":N, "undetermined_sources":[path..],
//!   "verdicts_seen":N,
//!   "false_positive_candidates":[{"gate","rule_id","count"}..],
//!   "missed_detection_candidates":[{"gate","rule_id","count"}..]}`
//! both candidate arrays sorted ascending by (gate, rule_id). Exit: 0 ok,
//! 2 undetermined (candidates still printed), nonzero (!=0,!=2) no_data.
//!
//! Candidate rules: a block/deny/ask verdict of (gate, rule) in session S is a
//! false-positive candidate iff a LATER `skip_consumed` for the same gate and
//! session exists. An `allow` verdict of (gate, rule) in session S is a
//! missed-detection candidate iff a LATER churn record for S exists.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static N: AtomicU64 = AtomicU64::new(0);

fn sandbox(tag: &str) -> PathBuf {
    let n = N.fetch_add(1, Ordering::Relaxed);
    let d = std::env::temp_dir().join(format!("ow-mine-{tag}-{}-{n}", std::process::id()));
    std::fs::create_dir_all(d.join("home")).unwrap();
    std::fs::create_dir_all(d.join("logs/usage")).unwrap();
    std::fs::create_dir_all(d.join("logs/blocks")).unwrap();
    std::fs::create_dir_all(d.join("logs/gates/donegate")).unwrap();
    d
}

fn put(d: &Path, rel: &str, lines: &[String]) {
    let mut s = lines.join("\n");
    s.push('\n');
    std::fs::write(d.join("logs").join(rel), s).unwrap();
}

fn v(ts: &str, gate: &str, outcome: &str, session: &str, rule: &str) -> String {
    format!(
        r#"{{"v":1,"ts":"{ts}","kind":"gate","name":"{gate}","sub":null,"outcome":"{outcome}","session":"{session}","rule":"{rule}"}}"#
    )
}

fn skip(ts: &str, session: &str) -> String {
    format!(r#"{{"event":"skip_consumed","session":"{session}","reason":"human","ts":"{ts}"}}"#)
}

fn churn(ts: &str, session: &str, kind: &str, sha: &str) -> String {
    format!(r#"{{"session":"{session}","kind":"{kind}","sha":"{sha}","ts":"{ts}"}}"#)
}

fn mine(d: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_overwatch"))
        .args(["mine", "--logs"])
        .arg(d.join("logs"))
        .arg("--json")
        .env("HOME", d.join("home"))
        .env("HARNESS_USAGE_DIR", d.join("empty-not-used"))
        .current_dir(d)
        .output()
        .unwrap()
}

fn json(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout not JSON ({e}); status={:?} stdout={} stderr={}",
            o.status,
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    })
}

fn rows(v: &Value, key: &str) -> Vec<(String, String, u64)> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("missing array {key}: {v}"))
        .iter()
        .map(|r| {
            (
                r["gate"].as_str().unwrap().to_string(),
                r["rule_id"].as_str().unwrap().to_string(),
                r["count"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn seed_basic(d: &Path) {
    put(
        d,
        "usage/2026-12-20.jsonl",
        &[
            v("2026-12-20T10:00:00Z", "donegate", "block", "s1", "tests-red"),
            v("2026-12-20T10:01:00Z", "donegate", "block", "s2", "tests-red"),
            v("2026-12-20T10:02:00Z", "donegate", "block", "s3", "dirty-tree"),
            v("2026-12-20T10:03:00Z", "donegate", "block", "s11", "aaa-rule"),
            v("2026-12-20T10:04:00Z", "donegate", "block", "s10", "tests-red"),
            v("2026-12-20T11:00:00Z", "blastguard", "allow", "s4", "r-allow"),
            v("2026-12-20T11:01:00Z", "blastguard", "allow", "s5", "r-allow"),
            v("2026-12-20T11:02:00Z", "blastguard", "allow", "s6", "other"),
        ],
    );
    put(
        d,
        "gates/donegate/log.jsonl",
        &[
            skip("2026-12-20T10:30:00Z", "s1"),
            skip("2026-12-20T10:31:00Z", "s2"),
            skip("2026-12-20T10:32:00Z", "s11"),
            // no preceding block for s9: not a candidate
            skip("2026-12-20T10:33:00Z", "s9"),
            // s10's override is EARLIER than its block: not a candidate
            skip("2026-12-20T09:00:00Z", "s10"),
        ],
    );
    put(
        d,
        "churn.jsonl",
        &[
            churn("2026-12-21T09:00:00Z", "s4", "fix", "aaa111"),
            churn("2026-12-21T09:05:00Z", "s5", "revert", "bbb222"),
            // churn for a session with no gate pass: unattributable, ignored
            churn("2026-12-21T09:06:00Z", "s8", "fix", "ccc333"),
        ],
    );
    put(d, "blocks/blocks.jsonl", &[]);
}

#[test]
fn block_then_human_override_is_false_positive_candidate_per_gate_rule() {
    let d = sandbox("fp");
    seed_basic(&d);
    let o = mine(&d);
    assert_eq!(o.status.code(), Some(0), "stderr={}", String::from_utf8_lossy(&o.stderr));
    let j = json(&o);
    assert_eq!(j["status"], "ok");
    let fp = rows(&j, "false_positive_candidates");
    assert_eq!(
        fp,
        vec![
            ("donegate".into(), "aaa-rule".into(), 1),
            ("donegate".into(), "tests-red".into(), 2),
        ],
        "s3 (no override), s9 (override w/o block), s10 (override before block) must not count"
    );
}

#[test]
fn allow_then_fix_or_revert_is_missed_detection_candidate_per_gate_rule() {
    let d = sandbox("md");
    seed_basic(&d);
    let j = json(&mine(&d));
    let md = rows(&j, "missed_detection_candidates");
    assert_eq!(
        md,
        vec![("blastguard".into(), "r-allow".into(), 2)],
        "s6 had no churn, s8 churn had no gate pass"
    );
}

#[test]
fn output_is_grouped_deterministic_and_counts_verdicts() {
    let d = sandbox("det");
    seed_basic(&d);
    let a = mine(&d).stdout;
    let b = mine(&d).stdout;
    assert_eq!(a, b, "two runs over the same logs must be byte-identical");
    let j: Value = serde_json::from_slice(&a).unwrap();
    assert_eq!(j["verdicts_seen"], 8, "denominator: all 8 verdict lines read");
    assert_eq!(j["undetermined_lines"], 0);
}

#[test]
fn corrupt_log_line_is_undetermined_not_dropped_not_clean() {
    let d = sandbox("corrupt");
    seed_basic(&d);
    let mut lines = vec![v("2026-12-20T12:00:00Z", "donegate", "block", "s20", "tests-red")];
    lines.push("{this is not json".to_string());
    put(&d, "usage/2026-12-22.jsonl", &lines);
    let o = mine(&d);
    assert_eq!(o.status.code(), Some(2), "undetermined must be exit 2");
    let j = json(&o);
    assert_eq!(j["status"], "undetermined");
    assert_eq!(j["undetermined_lines"], 1);
    assert!(
        j["undetermined_sources"].to_string().contains("2026-12-22.jsonl"),
        "the corrupt file must be named: {j}"
    );
    // Findings from the readable lines are still reported.
    assert_eq!(rows(&j, "false_positive_candidates").len(), 2);
}

#[test]
fn corrupt_blocks_jsonl_is_undetermined_even_when_no_candidates_found() {
    let d = sandbox("corrupt-only");
    put(&d, "usage/2026-12-20.jsonl", &[v("2026-12-20T10:00:00Z", "donegate", "block", "s1", "r")]);
    put(&d, "blocks/blocks.jsonl", &["garbage".to_string()]);
    let o = mine(&d);
    let j = json(&o);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(j["status"], "undetermined", "0 candidates must not read as clean: {j}");
}

#[test]
fn empty_logs_report_no_data_not_success_looking_zero() {
    let d = sandbox("empty");
    let o = mine(&d);
    let j = json(&o);
    assert_eq!(j["status"], "no_data", "{j}");
    assert!(
        !o.status.success(),
        "no data must not exit 0 like a clean run (exit {:?})",
        o.status.code()
    );
    assert_ne!(o.status.code(), Some(2), "no_data is distinct from undetermined");
}
