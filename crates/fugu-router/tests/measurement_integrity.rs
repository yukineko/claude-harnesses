#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Measurement integrity: fugu-router's statistics must measure what they
//! claim, and every "no data" must be distinguishable from 0 / pass.
//!
//! Written by an independent test author (not the implementer). Every test
//! drives the real binary (`CARGO_BIN_EXE_fugu-router`) with `HOME` = a
//! scratch dir, so the real `~/.fugu-router` is never touched.
//!
//! # Output contract the implementer must follow
//!
//! `fugu-router stats --json` (top level gains one key, each model entry
//! gains two keys; existing keys such as `episodes`, `cost_coverage` stay):
//!
//! * `skipped_lines`: integer, number of non-empty store lines that could not
//!   be parsed and were skipped. Always present; `0` only means "all lines
//!   parsed". The text form of `stats` prints a line containing the word
//!   `skipped` and the count whenever the count is non-zero.
//! * `models.<tier>.verifier`: `{"n", "passes", "pass_rate"}` computed ONLY
//!   over verifier-verdict episodes, i.e. scored condukt episodes whose
//!   `class` is not `"merge"`. `pass_rate` is `null` (never 0, never 1) when
//!   `n == 0`.
//! * `models.<tier>.merge_churn`: `{"n", "clean", "clean_rate"}` over
//!   `class == "merge"` episodes (harvest rows: "no fix/revert followed").
//!   Merge rows are never added to `verifier`. The text form labels these
//!   rows with the word `churn`. `clean_rate` is `null` when `n == 0`.
//! * `models.<tier>.cost_per_verified_pass`: `{"n", "usd"}`. `n` counts
//!   verifier-verdict episodes (as above) WITH a measured cost; `usd` is the
//!   sum of those costs divided by the number of passes among them. `usd` is
//!   `null` (unmeasured) when `n == 0` or when those rows contain no pass.
//!   Merge rows never contribute.
//!
//! `fugu-router agent-record` (SubagentStop) adds to the unscored subagent
//! episode: `agent_id` (from the payload), and when the transcript's assistant
//! lines carry `message.usage`: `tokens_input`, `tokens_output`,
//! `tokens_cache_read`, `tokens_cache_creation` (sums over those lines, from
//! `input_tokens`, `output_tokens`, `cache_read_input_tokens`,
//! `cache_creation_input_tokens`). With no usage anywhere those keys are ABSENT
//! (or null), never `0`.
//!
//! `harness_core::model_policy` must export `CONTROL_SUBAGENT_TYPES` (a
//! `pub const` slice of string literals) and fugu-router's `agent-model` hook
//! must use it instead of a local `CONTROLS` copy.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

const EXE: &str = env!("CARGO_BIN_EXE_fugu-router");
const DAY: u64 = 86_400;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn temp_home(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("fugu-measure-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn store_path(home: &Path) -> PathBuf {
    home.join(".fugu-router").join("episodes.jsonl")
}

fn write_store(home: &Path, body: &str) {
    std::fs::create_dir_all(home.join(".fugu-router")).unwrap();
    std::fs::write(store_path(home), body).unwrap();
}

fn read_store(home: &Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(store_path(home))
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("store line not JSON: {e}: {l}"))
        })
        .collect()
}

fn run(home: &Path, cwd: &Path, args: &[&str], stdin: &str) -> Output {
    let mut child = harness_core::git_env::scrub(&mut Command::new(EXE))
        .args(args)
        .env("HOME", home)
        .env_remove("FUGU_ROUTER_MODE")
        .env_remove("FUGU_ROUTER_AUTO_MODEL")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(mut si) = child.stdin.take() {
        let _ = si.write_all(stdin.as_bytes());
    }
    child.wait_with_output().unwrap()
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn ep(class: &str, model: &str, pass: bool, cost: Option<f64>) -> String {
    let mut v = serde_json::json!({
        "ts": 1_700_000_000u64,
        "title": "T\nB",
        "touched_files": ["a.rs"],
        "class": class,
        "model": model,
        "role": "worker",
        "pass": pass,
    });
    if let Some(c) = cost {
        v["cost_usd"] = serde_json::json!(c);
    }
    format!("{v}\n")
}

fn stats_json(home: &Path) -> serde_json::Value {
    let o = run(home, home, &["stats", "--json"], "");
    assert_eq!(
        o.status.code(),
        Some(0),
        "stats --json: {}",
        text(&o.stderr)
    );
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("stats --json not JSON ({e}): {}", text(&o.stdout)))
}

// ---------------------------------------------------------------- (1) harvest

fn git_at(dir: &Path, ts: u64, args: &[&str]) -> String {
    let date = format!("@{ts} +0000");
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date)
        .env("HOME", dir)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {}", text(&out.stderr));
    text(&out.stdout).trim().to_string()
}

#[test]
fn harvest_with_over_200kb_merge_log_completes_and_records_all_merges() {
    let home = temp_home("harvest");
    let repo = home.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git_at(&repo, now() - 60 * DAY, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("base.txt"), "b").unwrap();
    git_at(&repo, now() - 59 * DAY, &["add", "-A"]);
    git_at(&repo, now() - 59 * DAY, &["commit", "-q", "-m", "init"]);

    // 25 merges with ~10 KB subjects: the `git log --merges` output alone is
    // > 200 KB, far above a 64 KB pipe buffer.
    const MERGES: usize = 25;
    let pad = "x".repeat(10_000);
    for i in 0..MERGES {
        let t = now() - 20 * DAY + (i as u64) * 600;
        let br = format!("b{i}");
        git_at(&repo, t, &["checkout", "-q", "-b", &br, "main"]);
        std::fs::write(repo.join(format!("m{i}.txt")), format!("{i}")).unwrap();
        git_at(&repo, t, &["add", "-A"]);
        git_at(
            &repo,
            t,
            &[
                "commit",
                "-q",
                "-m",
                "feat: m\n\nCo-Authored-By: Claude Opus 4 <noreply@anthropic.com>",
            ],
        );
        git_at(&repo, t + 60, &["checkout", "-q", "main"]);
        git_at(
            &repo,
            t + 60,
            &[
                "merge",
                "-q",
                "--no-ff",
                "-m",
                &format!("Merge {i} {pad}"),
                &br,
            ],
        );
    }
    let log = git_at(
        &repo,
        now(),
        &[
            "log",
            "--first-parent",
            "--merges",
            "--format=%H%x1f%ct%x1f%s",
            "main",
        ],
    );
    assert!(
        log.len() > 200_000,
        "fixture too small: {} bytes",
        log.len()
    );

    let o = run(&home, &repo, &["harvest"], "");
    let (out, err) = (text(&o.stdout), text(&o.stderr));
    assert_eq!(o.status.code(), Some(0), "harvest failed: {out} {err}");
    assert!(
        !err.to_lowercase().contains("timed out") && !out.to_lowercase().contains("timed out"),
        "harvest timed out on a large merge log: {out} {err}"
    );
    let eps = read_store(&home);
    let merges = eps.iter().filter(|e| e["class"] == "merge").count();
    assert_eq!(
        merges, MERGES,
        "every merge must be recorded; out={out} err={err}"
    );
}

// ------------------------------------------- (2) verifier vs merge churn split

#[test]
fn stats_keep_verifier_verdicts_and_merge_churn_separate() {
    let home = temp_home("split");
    let mut s = String::new();
    // opus: 1 of 2 verifier verdicts pass; 10 merge rows, all clean.
    s += &ep("parallel", "opus", true, None);
    s += &ep("parallel", "opus", false, None);
    for _ in 0..10 {
        s += &ep("merge", "opus", true, None);
    }
    // sonnet: ONLY merge rows -> verifier pass rate is unmeasured.
    for _ in 0..3 {
        s += &ep("merge", "sonnet", true, None);
    }
    write_store(&home, &s);
    let v = stats_json(&home);

    let opus = &v["models"]["opus"];
    assert_eq!(opus["verifier"]["n"], 2, "verifier n; got {opus}");
    assert_eq!(opus["verifier"]["passes"], 1, "verifier passes; got {opus}");
    assert_eq!(
        opus["verifier"]["pass_rate"].as_f64(),
        Some(0.5),
        "merge rows must not be pooled into the verifier pass rate; got {opus}"
    );
    assert_eq!(opus["merge_churn"]["n"], 10, "merge_churn n; got {opus}");
    assert_eq!(
        opus["merge_churn"]["clean"], 10,
        "merge_churn clean; got {opus}"
    );

    let sonnet = &v["models"]["sonnet"];
    assert_eq!(
        sonnet["verifier"]["n"], 0,
        "sonnet has no verdicts; got {sonnet}"
    );
    assert!(
        sonnet["verifier"]["pass_rate"].is_null(),
        "no verifier verdicts must be null (unmeasured), not 0/1; got {sonnet}"
    );
    assert_eq!(sonnet["merge_churn"]["n"], 3, "got {sonnet}");

    let o = run(&home, &home, &["stats"], "");
    let t = text(&o.stdout).to_lowercase();
    assert!(
        t.contains("churn"),
        "text stats must label merge rows as churn: {t}"
    );
}

// ------------------------------------------------- (3) agent-record token usage

const TOOL_USE_ID: &str = "toolu_01ABC";
const AGENT_ID: &str = "ab9f3a2ff61d54b06";

fn record_subagent(tag: &str, transcript: &str) -> serde_json::Value {
    let home = temp_home(tag);
    let proj = home.join("t/proj");
    std::fs::create_dir_all(proj.join("S/subagents")).unwrap();
    let main_t = proj.join("S.jsonl");
    std::fs::write(&main_t, "").unwrap();
    let agent_t = proj.join(format!("S/subagents/agent-{AGENT_ID}.jsonl"));
    std::fs::write(&agent_t, transcript).unwrap();
    std::fs::write(
        proj.join(format!("S/subagents/agent-{AGENT_ID}.meta.json")),
        format!(
            r#"{{"agentType":"general-purpose","description":"D","toolUseId":"{TOOL_USE_ID}","model":"sonnet"}}"#
        ),
    )
    .unwrap();
    let payload = serde_json::json!({
        "session_id": "c82ed0c9-0000-0000-0000-000000000000",
        "transcript_path": main_t,
        "cwd": "/tmp",
        "permission_mode": "auto",
        "agent_id": AGENT_ID,
        "agent_type": "general-purpose",
        "hook_event_name": "SubagentStop",
        "stop_hook_active": false,
        "agent_transcript_path": agent_t,
    })
    .to_string();
    let o = run(&home, &home, &["agent-record"], &payload);
    assert_eq!(
        o.status.code(),
        Some(0),
        "agent-record: {}",
        text(&o.stderr)
    );
    let eps = read_store(&home);
    assert_eq!(
        eps.len(),
        1,
        "one episode expected: {eps:?} {}",
        text(&o.stderr)
    );
    eps.into_iter().next().unwrap()
}

#[test]
fn agent_record_sums_transcript_usage_and_records_agent_id() {
    let tr = concat!(
        r#"{"type":"user","message":{"role":"user","content":"P"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"x"}],"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200}}}"#,
        "\n",
        r#"{"type":"assistant","message":{"id":"m2","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"y"}],"usage":{"input_tokens":30,"output_tokens":20,"cache_read_input_tokens":500,"cache_creation_input_tokens":0}}}"#,
        "\n",
    );
    let e = record_subagent("usage", tr);
    assert_eq!(e["agent_id"], AGENT_ID, "agent_id; got {e}");
    assert_eq!(e["tokens_input"], 130, "tokens_input; got {e}");
    assert_eq!(e["tokens_output"], 70, "tokens_output; got {e}");
    assert_eq!(e["tokens_cache_read"], 1500, "tokens_cache_read; got {e}");
    assert_eq!(
        e["tokens_cache_creation"], 200,
        "tokens_cache_creation; got {e}"
    );
}

#[test]
fn agent_record_without_usage_records_tokens_as_absent_not_zero() {
    let tr = concat!(
        r#"{"type":"user","message":{"role":"user","content":"P"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"y"}]}}"#,
        "\n",
    );
    let e = record_subagent("nousage", tr);
    for k in [
        "tokens_input",
        "tokens_output",
        "tokens_cache_read",
        "tokens_cache_creation",
    ] {
        assert!(
            e.get(k).is_none_or(serde_json::Value::is_null),
            "{k} must be absent/null when the transcript has no usage, got {e}"
        );
    }
}

// ------------------------------------------------------ (4) malformed lines

#[test]
fn stats_report_skipped_malformed_store_lines() {
    let home = temp_home("malformed");
    let mut s = String::new();
    s += &ep("parallel", "sonnet", true, None);
    s += "{this is not json\n";
    s += &ep("parallel", "sonnet", true, None);
    write_store(&home, &s);
    let v = stats_json(&home);
    assert_eq!(
        v["skipped_lines"], 1,
        "skipped_lines must count the bad line; got {v}"
    );
    let o = run(&home, &home, &["stats"], "");
    let t = text(&o.stdout).to_lowercase();
    assert!(
        t.lines().any(|l| l.contains("skipped") && l.contains('1')),
        "text stats must show the skipped count: {t}"
    );
}

#[test]
fn stats_on_clean_store_report_zero_skipped_lines_explicitly() {
    let home = temp_home("clean");
    write_store(&home, &ep("parallel", "sonnet", true, None));
    let v = stats_json(&home);
    assert_eq!(
        v["skipped_lines"], 0,
        "present and zero on a clean store; got {v}"
    );
}

// ----------------------------------------------------------- (5) tier folding

#[test]
fn full_model_ids_fold_into_tiers_per_model_policy() {
    use harness_core::model_policy::{canonical_tier, Tier};
    assert_eq!(canonical_tier("claude-opus-5-5"), Some(Tier::Opus));
    assert_eq!(canonical_tier("claude-sonnet-5-5"), Some(Tier::Sonnet));

    let home = temp_home("fold");
    let mut s = String::new();
    s += &ep("parallel", "claude-opus-5-5", true, None);
    s += &ep("parallel", "claude-sonnet-5-5", true, None);
    write_store(&home, &s);
    let v = stats_json(&home);
    let models = v["models"].as_object().unwrap();
    let mut keys: Vec<&str> = models.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec!["opus", "sonnet"],
        "full ids must fold into tiers, got {models:?}"
    );
}

// ------------------------------------------------ (6) cost per verified pass

#[test]
fn cost_per_verified_pass_only_over_measured_cost_rows() {
    let home = temp_home("cpvp");
    let mut s = String::new();
    // sonnet verifier rows: pass $1, fail $3, pass (no cost), pass $2.
    s += &ep("parallel", "sonnet", true, Some(1.0));
    s += &ep("parallel", "sonnet", false, Some(3.0));
    s += &ep("parallel", "sonnet", true, None);
    s += &ep("parallel", "sonnet", true, Some(2.0));
    // A merge row with cost must not contribute.
    s += &ep("merge", "sonnet", true, Some(100.0));
    // opus: verdicts exist but no cost anywhere.
    s += &ep("parallel", "opus", true, None);
    write_store(&home, &s);
    let v = stats_json(&home);

    let c = &v["models"]["sonnet"]["cost_per_verified_pass"];
    assert_eq!(
        c["n"], 3,
        "n counts verdict rows with measured cost; got {c}"
    );
    assert_eq!(
        c["usd"].as_f64(),
        Some(3.0),
        "(1+3+2)/2 passes = 3.0; got {c}"
    );

    let o = &v["models"]["opus"]["cost_per_verified_pass"];
    assert_eq!(o["n"], 0, "no measured cost; got {o}");
    assert!(
        o["usd"].is_null(),
        "n=0 must be null (unmeasured), not 0; got {o}"
    );
}

// ------------------------------------------------------ (7) control list

fn model_policy_controls() -> Vec<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("../harness-core/src/model_policy.rs");
    let src = std::fs::read_to_string(&p).unwrap();
    let start = src
        .find("pub const CONTROL_SUBAGENT_TYPES")
        .unwrap_or_else(|| panic!("harness_core::model_policy must define CONTROL_SUBAGENT_TYPES"));
    let rest = &src[start..];
    let end = rest
        .find("];")
        .expect("CONTROL_SUBAGENT_TYPES literal must end with ];");
    let body = &rest[rest.find('=').expect("const has an initializer")..end];
    let mut out = Vec::new();
    let mut parts = body.split('"');
    parts.next();
    while let Some(lit) = parts.next() {
        out.push(lit.to_string());
        parts.next();
    }
    assert!(!out.is_empty(), "CONTROL_SUBAGENT_TYPES must not be empty");
    out
}

#[test]
fn fugu_router_has_no_local_controls_copy() {
    // Undeterminable (const absent / empty) panics inside the helper = FAIL.
    let controls = model_policy_controls();
    fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for ent in std::fs::read_dir(dir).unwrap() {
            let p = ent.unwrap().path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|e| e == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = Vec::new();
    rs_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(!files.is_empty(), "no source files found under src/");
    for f in files {
        let body = std::fs::read_to_string(&f).unwrap();
        for c in &controls {
            assert!(
                !body.contains(&format!("\"{c}\"")),
                "{} repeats the control literal \"{c}\"; use harness_core::model_policy::CONTROL_SUBAGENT_TYPES instead of a local copy",
                f.display()
            );
        }
    }
}

#[test]
fn agent_model_follows_the_model_policy_role_split() {
    use harness_core::model_policy::Role;
    // Re-anchored (user ruling 2026-12-06, same role split as modelguard): a
    // control keeps its learned pick when Role::Verifier permits it; every
    // other spawn is an implementer (Role::Implementer permits sonnet only).
    let controls = model_policy_controls();
    let emitted = |home: &Path, ty: &str| -> Option<String> {
        let payload = serde_json::json!({
            "session_id": "S", "hook_event_name": "PreToolUse", "tool_name": "Agent",
            "tool_use_id": "toolu_x", "cwd": "/tmp",
            "tool_input": {"description": "D", "prompt": "P", "subagent_type": ty},
        })
        .to_string();
        let o = run(home, home, &["agent-model"], &payload);
        assert_eq!(o.status.code(), Some(0), "{ty}: {}", text(&o.stderr));
        let out = text(&o.stdout);
        if out.trim().is_empty() {
            return None;
        }
        let v: serde_json::Value = serde_json::from_str(out.trim())
            .unwrap_or_else(|e| panic!("{ty}: stdout not JSON ({e}): {out}"));
        Some(
            v["hookSpecificOutput"]["updatedInput"]["model"]
                .as_str()
                .unwrap_or_else(|| panic!("{ty}: emitted without a model: {v}"))
                .to_string(),
        )
    };
    let seed = |home: &Path, types: &[String], good: &str, bad: &str| {
        let mut s = String::new();
        for t in types {
            for i in 0..5u64 {
                for (m, pass) in [(good, true), (bad, false)] {
                    if m.is_empty() {
                        continue;
                    }
                    let v = serde_json::json!({
                        "ts": 1_700_000_000u64 + i, "title": "D\nP",
                        "touched_files": [format!("agent:{t}")], "class": "parallel",
                        "model": m, "role": "worker", "pass": pass,
                    });
                    s += &format!("{v}\n");
                }
            }
        }
        write_store(home, &s);
    };

    // History where opus clears the work and sonnet does not.
    let home = temp_home("controls");
    let mut types: Vec<String> = controls.clone();
    types.push("general-purpose".to_string());
    seed(&home, &types, "opus", "sonnet");

    // (a) every control: nothing, or a model Role::Verifier permits.
    let mut learned_opus_seen = false;
    for t in &controls {
        if let Some(m) = emitted(&home, t) {
            assert!(
                Role::Verifier.permits(&m),
                "control {t} got {m:?}, which Role::Verifier does not permit"
            );
            learned_opus_seen |= m == "opus";
        }
    }
    // Proves the learned pick really is opus, so (b) below can tell an
    // implementer clamp from a hook that ignores the role split.
    assert!(
        learned_opus_seen,
        "no control kept the learned opus pick; the (b) check would prove nothing"
    );

    // (b) a non-control type gets an implementer-permitted model despite the
    // opus-best history (a hook that ignores the role split would emit opus).
    let m = emitted(&home, "general-purpose")
        .expect("a non-control type with history must get a model");
    assert!(
        Role::Implementer.permits(&m),
        "general-purpose got {m:?}; Role::Implementer permits sonnet only"
    );

    // (c) a control whose only history is a banned pick must not be given it.
    // NOTE: with the current Role table a Verifier permits every recognised
    // non-banned tier, so a banned/unknown pick is the only non-permitted one;
    // it is also rejected earlier by the non-tier guard, so (c) guards
    // "never emit a banned model", not the role split itself.
    let home2 = temp_home("controls-banned");
    seed(&home2, &controls[..1], "fable", "");
    let got = emitted(&home2, &controls[0]);
    assert!(
        got.as_deref().is_none_or(|m| Role::Verifier.permits(m)),
        "control {} was given non-permitted model {got:?}",
        controls[0]
    );
    assert_ne!(got.as_deref(), Some("fable"), "banned pick emitted");
}

// ------------------------------------------------ (8) UserPromptSubmit banner
//
// Banner contract (the prompt hook's additionalContext): the per-model
// outcome line for a model shows the VERIFIER tally as passes/n (merge rows
// excluded); merge rows appear separately, on a line containing the word
// churn and the merge row count; when store lines were skipped as malformed
// the banner has a line containing "skipped" and the count.

fn banner(home: &Path) -> String {
    let payload = r#"{"hook_event_name":"UserPromptSubmit","prompt":"add a login feature to the api","session_id":"S"}"#;
    let o = run(home, home, &["prompt"], payload);
    assert_eq!(o.status.code(), Some(0), "prompt hook: {}", text(&o.stderr));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("prompt hook stdout not JSON ({e}): {}", text(&o.stdout)));
    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or_else(|| panic!("no additionalContext in {v}"))
        .to_string()
}

#[test]
fn banner_does_not_pool_merge_churn_into_model_pass_rate() {
    let home = temp_home("banner");
    let mut s = String::new();
    s += &ep("parallel", "opus", true, None);
    s += &ep("parallel", "opus", false, None);
    for _ in 0..10 {
        s += &ep("merge", "opus", true, None);
    }
    write_store(&home, &s);
    let b = banner(&home);
    assert!(b.contains("per-model outcomes"), "banner not produced: {b}");
    let opus = b
        .lines()
        .find(|l| l.trim_start().starts_with("opus"))
        .unwrap_or_else(|| panic!("no opus line in banner: {b}"));
    assert!(
        opus.contains("1/2") && !opus.contains("11/12"),
        "opus line must show the verifier tally 1/2, not the pooled 11/12: {opus}"
    );
    assert!(
        b.lines()
            .any(|l| l.to_lowercase().contains("churn") && l.contains("10")),
        "merge rows must be labelled churn with their count (10): {b}"
    );
}

#[test]
fn banner_shows_skipped_malformed_lines() {
    let home = temp_home("banner-skip");
    let mut s = ep("parallel", "sonnet", true, None);
    s += "{not json\n";
    write_store(&home, &s);
    let b = banner(&home);
    assert!(
        b.lines()
            .any(|l| l.to_lowercase().contains("skipped") && l.contains('1')),
        "banner must show the skipped line count: {b}"
    );
}

// ------------------------------------------- (9) unmeasured must be spelled out

fn model_line<'a>(t: &'a str, model: &str) -> &'a str {
    t.lines()
        .find(|l| l.trim_start().starts_with(model))
        .unwrap_or_else(|| panic!("no {model} line in: {t}"))
}

fn merge_only_store() -> String {
    let mut s = ep("parallel", "opus", true, None);
    for _ in 0..3 {
        s += &ep("merge", "sonnet", true, None);
    }
    s
}

#[test]
fn text_stats_say_unmeasured_for_model_with_only_merge_rows() {
    let home = temp_home("unm-text");
    write_store(&home, &merge_only_store());
    let o = run(&home, &home, &["stats"], "");
    let t = text(&o.stdout);
    let l = model_line(&t, "sonnet");
    assert!(
        l.to_lowercase().contains("unmeasured") && !l.contains("0%") && !l.contains("0/0"),
        "verifier-less model must read unmeasured, not 0% or 0/0: {l}"
    );
}

#[test]
fn banner_says_unmeasured_for_model_with_only_merge_rows() {
    let home = temp_home("unm-banner");
    write_store(&home, &merge_only_store());
    let b = banner(&home);
    let l = model_line(&b, "sonnet");
    assert!(
        l.to_lowercase().contains("unmeasured") && !l.contains("0%") && !l.contains("0/0"),
        "verifier-less model must read unmeasured, not 0% or 0/0: {l}"
    );
}

#[test]
fn null_not_zero_for_undefined_rates() {
    let home = temp_home("nulls");
    let mut s = String::new();
    // sonnet: one measured-cost verifier row that FAILED -> no pass to divide by.
    s += &ep("parallel", "sonnet", false, Some(3.0));
    // opus: verifier rows only, no merge rows -> churn rate undefined.
    s += &ep("parallel", "opus", true, Some(1.0));
    write_store(&home, &s);
    let v = stats_json(&home);
    let c = &v["models"]["sonnet"]["cost_per_verified_pass"];
    assert_eq!(c["n"], 1, "n counts the measured-cost row; got {c}");
    assert!(
        c["usd"].is_null(),
        "n>0 with zero passes must be null, not 0/inf; got {c}"
    );
    let m = &v["models"]["opus"]["merge_churn"];
    assert_eq!(m["n"], 0, "no merge rows; got {m}");
    assert!(
        m["clean_rate"].is_null(),
        "clean_rate with n==0 must be null; got {m}"
    );
}

// ------------------------------------------- (10) tier folding must match policy

#[test]
fn tier_folding_agrees_with_model_policy_on_borrowed_names() {
    use harness_core::model_policy::{canonical_tier, is_banned, Tier};
    // The policy's verdicts for the names below (checked here, so a policy
    // change shows up as a failure rather than a silent drift).
    let bedrock = "us.anthropic.claude-sonnet-4-5-v1:0";
    let upper = "Claude-Opus-5-5";
    let banned = "claude-fable-opus-5";
    let two = "claude-opus-sonnet-5";
    assert_eq!(canonical_tier(bedrock), Some(Tier::Sonnet));
    assert_eq!(canonical_tier(upper), Some(Tier::Opus));
    assert!(is_banned(banned), "policy bans fable names");
    assert_eq!(canonical_tier(two), None, "two tiers is undetermined");

    let home = temp_home("fold2");
    let mut s = String::new();
    for m in [bedrock, upper, banned, two] {
        s += &ep("parallel", m, true, None);
    }
    write_store(&home, &s);
    let v = stats_json(&home);
    let models = v["models"].as_object().unwrap();
    assert_eq!(
        models.get("sonnet").map(|m| m["count"].clone()),
        Some(serde_json::json!(1)),
        "{bedrock} must fold to sonnet like canonical_tier; got {models:?}"
    );
    assert_eq!(
        models.get("opus").map(|m| m["count"].clone()),
        Some(serde_json::json!(1)),
        "{upper} folds to opus and the banned {banned} must NOT; got {models:?}"
    );
    assert!(
        models.contains_key(banned) && models.contains_key(two),
        "banned and ambiguous names stay un-tiered under their own name; got {models:?}"
    );
}

// ------------------------------------------------ (11) usage dedup by message.id

#[test]
fn agent_record_counts_a_repeated_message_id_once() {
    let tr = concat!(
        r#"{"type":"user","message":{"role":"user","content":"P"}}"#,
        "\n",
        r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"x"}],"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200}}}"#,
        "\n",
        r#"{"type":"assistant","message":{"id":"m1","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"tool_use","id":"t","name":"X","input":{}}],"usage":{"input_tokens":100,"output_tokens":50,"cache_read_input_tokens":1000,"cache_creation_input_tokens":200}}}"#,
        "\n",
        r#"{"type":"assistant","message":{"id":"m2","role":"assistant","model":"claude-sonnet-5-5","content":[{"type":"text","text":"y"}],"usage":{"input_tokens":30,"output_tokens":20,"cache_read_input_tokens":500,"cache_creation_input_tokens":0}}}"#,
        "\n",
    );
    let e = record_subagent("dedup", tr);
    assert_eq!(e["tokens_input"], 130, "m1 counted once; got {e}");
    assert_eq!(e["tokens_output"], 70, "got {e}");
    assert_eq!(e["tokens_cache_read"], 1500, "got {e}");
    assert_eq!(e["tokens_cache_creation"], 200, "got {e}");
}
