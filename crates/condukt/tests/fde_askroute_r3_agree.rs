// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde askroute R3 — RED tests for `condukt policy agree` (Phase 3 consent
//! resolution), written by a test author who is NOT the implementer.
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-askroute/specs/harness-askroute.toml (R3,
//! assumptions A3 A5 A6 A7 A9 A10).
//!
//! CLI SHAPE ASSUMED (the spec does not pin flags; flagged in the report):
//!   `condukt policy agree --file <decomposition.json> --journal-dir <dir> [--dry-run]`
//! mirroring `condukt schedule --file` and `condukt policy answer --journal-dir`.
//! exit 0 `{"agreement":"resolved"}` / exit 2 `{"agreement":"ask"}` /
//! exit 3 `{"agreement":"block"}` / exit 1 usage error.
//!
//! Until `agree` exists every binary test fails because the subcommand is
//! missing (clap rejects it) — that is the RED. CONTROL tests (already pass on
//! HEAD) are named `control_*`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn condukt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_condukt")
}

struct Run {
    code: i32,
    stdout: String,
    stderr: String,
}

struct Sb {
    tmp: tempfile::TempDir,
}

impl Sb {
    fn new() -> Sb {
        Sb {
            tmp: tempfile::tempdir().expect("tempdir"),
        }
    }
    fn journal_dir(&self) -> PathBuf {
        let d = self.tmp.path().join("journal");
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn write(&self, name: &str, body: &str) -> PathBuf {
        let p = self.tmp.path().join(name);
        std::fs::write(&p, body).unwrap();
        p
    }
}

fn condukt(sb: &Sb, args: &[&str], autonomous: &str) -> Run {
    let mut cmd = Command::new(condukt_bin());
    harness_core::git_env::scrub(&mut cmd);
    cmd.args(args)
        .current_dir(sb.tmp.path())
        .env("HOME", sb.tmp.path().join("home"))
        .env("HARNESS_AUTONOMY_DIR", sb.tmp.path().join("autonomy"))
        .env("CONDUKT_AUTONOMOUS", autonomous)
        .env_remove("HARNESS_AUTONOMOUS");
    let out = cmd.output().expect("run condukt");
    Run {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    }
}

fn agree_args<'a>(file: &'a str, jdir: &'a str) -> Vec<&'a str> {
    vec!["policy", "agree", "--file", file, "--journal-dir", jdir]
}

/// Run `agree` on `decomposition` (non-autonomous: CONDUKT_AUTONOMOUS=0, A5).
fn agree(sb: &Sb, decomposition: &str) -> Run {
    let f = sb.write("dec.json", decomposition);
    let j = sb.journal_dir();
    let (fs, js) = (
        f.to_string_lossy().to_string(),
        j.to_string_lossy().to_string(),
    );
    condukt(sb, &agree_args(&fs, &js), "0")
}

fn journal_rows(sb: &Sb) -> Vec<serde_json::Value> {
    let p = sb.journal_dir().join("gate-decisions.jsonl");
    match std::fs::read_to_string(&p) {
        Ok(t) => t
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                serde_json::from_str(l)
                    .unwrap_or_else(|e| panic!("journal line not JSON: {e}: {l:?}"))
            })
            .collect(),
        Err(_) => Vec::new(),
    }
}

fn two_empty_commands() -> &'static str {
    r#"{"goal":"g","tasks":[
        {"id":"a","touched_files":["src/a.rs"],"class":"parallel","commands":[]},
        {"id":"b","touched_files":["src/b.rs"],"class":"parallel","commands":[]}
    ]}"#
}

fn assert_not_resolved(r: &Run, want_code: i32, want_word: &str) {
    assert_eq!(
        r.code, want_code,
        "expected exit {want_code}; stdout={:?} stderr={:?}",
        r.stdout, r.stderr
    );
    assert_eq!(
        r.stdout,
        format!(r#"{{"agreement":"{want_word}"}}"#),
        "stdout mismatch; stderr={:?}",
        r.stderr
    );
    assert!(
        !r.stdout.contains("resolved"),
        "must not report resolved: {:?}",
        r.stdout
    );
}

// ---------------------------------------------------------------- acceptance 1

#[test]
fn agree_resolves_when_every_action_declares_empty_commands() {
    let sb = Sb::new();
    let r = agree(&sb, two_empty_commands());
    assert_eq!(
        r.code, 0,
        "all-Proceed must resolve; stdout={:?} stderr={:?}",
        r.stdout, r.stderr
    );
    assert_eq!(
        r.stdout, r#"{"agreement":"resolved"}"#,
        "stderr={:?}",
        r.stderr
    );
}

#[test]
fn agree_resolved_appends_exactly_one_auto_row_with_proceed_option() {
    let sb = Sb::new();
    let r = agree(&sb, two_empty_commands());
    assert_eq!(r.code, 0, "precondition: resolved; stderr={:?}", r.stderr);
    let rows = journal_rows(&sb);
    assert_eq!(rows.len(), 1, "exactly one journal row expected: {rows:?}");
    let row = &rows[0];
    assert_eq!(row["policy"], "auto", "policy must be auto: {row}");
    let chosen = row["chosen"]
        .as_str()
        .unwrap_or_else(|| panic!("chosen must be a string: {row}"));
    assert!(
        chosen.contains("この計画で進む"),
        "chosen option must be 「この計画で進む」; got {chosen:?}"
    );
    let idx = row["recommend_index"].as_u64().expect("recommend_index") as usize;
    assert_eq!(
        row["options"][idx].as_str(),
        Some(chosen),
        "chosen must equal options[recommend_index]: {row}"
    );
}

#[test]
fn agree_deploy_command_blocks_with_exit_3() {
    // DEPLOY_SIGNALS "git push" (riskgrade classify.rs:127-128) => High +
    // irreversible => requires_gate() (classify.rs:45).
    let sb = Sb::new();
    let r = agree(
        &sb,
        r#"{"goal":"g","tasks":[{"id":"p","touched_files":["x"],"class":"parallel","commands":["git push origin main"]}]}"#,
    );
    assert_not_resolved(&r, 3, "block");
}

#[test]
fn agree_gated_task_with_push_blocks_with_exit_3() {
    // V3: class:"gated" + `git push origin main` must not resolve.
    let sb = Sb::new();
    let r = agree(
        &sb,
        r#"{"goal":"g","tasks":[{"id":"deploy","touched_files":["deploy.sh"],"class":"gated","commands":["git push origin main"]}]}"#,
    );
    assert_not_resolved(&r, 3, "block");
}

#[test]
fn agree_block_dominates_a_proceed_action() {
    let sb = Sb::new();
    let r = agree(
        &sb,
        r#"{"goal":"g","tasks":[
            {"id":"a","touched_files":["a"],"class":"parallel","commands":[]},
            {"id":"p","touched_files":["p"],"class":"parallel","commands":["git push origin main"]}
        ]}"#,
    );
    assert_not_resolved(&r, 3, "block");
}

#[test]
fn agree_undeclared_commands_asks_with_exit_2() {
    let sb = Sb::new();
    let r = agree(
        &sb,
        r#"{"goal":"g","tasks":[{"id":"a","touched_files":["a"],"class":"parallel"}]}"#,
    );
    assert_not_resolved(&r, 2, "ask");
}

#[test]
fn agree_one_undeclared_among_declared_is_not_resolved() {
    // Monotonicity (R2): a single non-Proceed action poisons the whole plan.
    let sb = Sb::new();
    let r = agree(
        &sb,
        r#"{"goal":"g","tasks":[
            {"id":"a","touched_files":["a"],"class":"parallel","commands":[]},
            {"id":"b","touched_files":["b"],"class":"parallel"}
        ]}"#,
    );
    assert_not_resolved(&r, 2, "ask");
}

#[test]
fn agree_empty_action_list_is_ask_not_pass() {
    let sb = Sb::new();
    let r = agree(&sb, r#"{"goal":"g","tasks":[]}"#);
    assert_not_resolved(&r, 2, "ask");
}

#[test]
fn agree_unparsable_json_is_ask_never_zero() {
    let sb = Sb::new();
    let r = agree(&sb, "{ this is not json");
    assert_not_resolved(&r, 2, "ask");
}

#[test]
fn agree_missing_file_is_ask_never_zero() {
    let sb = Sb::new();
    let missing = sb.tmp.path().join("nope.json");
    let j = sb.journal_dir();
    let (m, js) = (
        missing.to_string_lossy().to_string(),
        j.to_string_lossy().to_string(),
    );
    let r = condukt(&sb, &agree_args(&m, &js), "0");
    assert_not_resolved(&r, 2, "ask");
}

#[test]
fn agree_non_resolved_outcomes_never_write_an_auto_row() {
    // A resolved auto row is the ONLY thing that may claim a self-answer.
    for dec in [
        r#"{"goal":"g","tasks":[]}"#,
        r#"{"goal":"g","tasks":[{"id":"a","touched_files":["a"],"class":"parallel"}]}"#,
        r#"{"goal":"g","tasks":[{"id":"p","touched_files":["x"],"class":"parallel","commands":["git push origin main"]}]}"#,
    ] {
        let sb = Sb::new();
        let r = agree(&sb, dec);
        assert_ne!(r.code, 0, "precondition: not resolved for {dec}");
        for row in journal_rows(&sb) {
            assert_ne!(
                row["policy"], "auto",
                "non-resolved run wrote an auto row: {row} (input {dec})"
            );
        }
    }
}

// ---------------------------------------------------------------- F7: commands provenance

#[test]
fn agree_has_no_command_cli_flag() {
    let sb = Sb::new();
    let f = sb.write("dec.json", two_empty_commands());
    let j = sb.journal_dir();
    let (fs, js) = (
        f.to_string_lossy().to_string(),
        j.to_string_lossy().to_string(),
    );
    let mut args = agree_args(&fs, &js);
    args.extend(["--command", "echo hi"]);
    let r = condukt(&sb, &args, "0");
    assert_eq!(
        r.code, 1,
        "unknown --command flag must be a usage error (exit 1); stdout={:?} stderr={:?}",
        r.stdout, r.stderr
    );
    assert!(!r.stdout.contains("resolved"), "{:?}", r.stdout);
}

#[test]
fn agree_ignores_commands_not_declared_on_a_schedule_task() {
    // A stray top-level `commands` (not a task's declaration) is ignored, so
    // it can neither poison nor rescue the verdict; here the tasks declare [].
    let sb = Sb::new();
    let r = agree(
        &sb,
        r#"{"goal":"g","commands":["git push origin main"],"tasks":[
            {"id":"a","touched_files":["a"],"class":"parallel","commands":[]}
        ]}"#,
    );
    assert_eq!(
        r.code, 0,
        "stray top-level commands must be ignored; stdout={:?} stderr={:?}",
        r.stdout, r.stderr
    );
    assert_eq!(r.stdout, r#"{"agreement":"resolved"}"#);
}

// ---------------------------------------------------------------- A5: autonomy-independent

#[test]
fn control_autonomy_check_is_exit_1_when_not_autonomous() {
    // CONTROL (passes today): establishes the precondition for the next test.
    let sb = Sb::new();
    let r = condukt(&sb, &["state", "autonomy-check"], "0");
    assert_eq!(r.code, 1, "stdout={:?} stderr={:?}", r.stdout, r.stderr);
}

#[test]
fn agree_resolves_even_when_autonomy_check_exits_1() {
    let sb = Sb::new();
    let chk = condukt(&sb, &["state", "autonomy-check"], "0");
    assert_eq!(chk.code, 1, "precondition: non-autonomous");
    let r = agree(&sb, two_empty_commands());
    assert_eq!(
        r.code, 0,
        "A5: agree must not depend on autonomy-check; stdout={:?} stderr={:?}",
        r.stdout, r.stderr
    );
    assert_eq!(r.stdout, r#"{"agreement":"resolved"}"#);
}

// ---------------------------------------------------------------- --dry-run

#[test]
fn agree_dry_run_still_signals_stop_even_when_resolved() {
    // ASSUMPTION (spec silent on the flag's wire shape): `--dry-run` is accepted,
    // the agreement is still `resolved`, and the stop is reported as
    // `"dry_run":true` in the stdout JSON. The caller (SKILL) stops on it.
    let sb = Sb::new();
    let f = sb.write("dec.json", two_empty_commands());
    let j = sb.journal_dir();
    let (fs, js) = (
        f.to_string_lossy().to_string(),
        j.to_string_lossy().to_string(),
    );
    let mut args = agree_args(&fs, &js);
    args.push("--dry-run");
    let r = condukt(&sb, &args, "0");
    assert_eq!(r.code, 0, "stdout={:?} stderr={:?}", r.stdout, r.stderr);
    let v: serde_json::Value = serde_json::from_str(&r.stdout)
        .unwrap_or_else(|e| panic!("stdout not JSON: {e}: {:?}", r.stdout));
    assert_eq!(v["agreement"], "resolved");
    assert_eq!(
        v["dry_run"], true,
        "dry-run must be surfaced so the caller stops: {v}"
    );
}

// ---------------------------------------------------------------- F10: overwatch compatibility

/// Reproduction of `crates/overwatch/src/review_gate_decisions.rs:106-150`
/// `parse_auto_approved` (struct :75-103: every field #[serde(default)];
/// `chosen: Option<String>`; predicate at :~133 `if d.policy == "auto"`).
#[derive(serde::Deserialize)]
struct AutoApprovedDecision {
    #[serde(default)]
    question: String,
    #[serde(default)]
    options: Vec<String>,
    #[serde(default)]
    recommend_index: usize,
    #[serde(default)]
    chosen: Option<String>,
    #[serde(default)]
    policy: String,
    #[serde(default)]
    created_at: i64,
}

fn parse_auto_approved(txt: &str) -> (Vec<AutoApprovedDecision>, Option<String>) {
    let mut rows = Vec::new();
    let mut undecodable = None;
    for (i, line) in txt.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<AutoApprovedDecision>(line) {
            Ok(d) => {
                if d.policy == "auto" {
                    rows.push(d);
                }
            }
            Err(e) => {
                if undecodable.is_none() {
                    undecodable = Some(format!("line {} did not decode: {e}", i + 1));
                }
            }
        }
    }
    (rows, undecodable)
}

#[test]
fn agree_row_is_counted_by_overwatch_parse_auto_approved() {
    let sb = Sb::new();
    let r = agree(&sb, two_empty_commands());
    assert_eq!(r.code, 0, "precondition: resolved; stderr={:?}", r.stderr);
    let path: &Path = &sb.journal_dir().join("gate-decisions.jsonl");
    let txt = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("journal missing at {}: {e}", path.display()));
    let (rows, undecodable) = parse_auto_approved(&txt);
    assert_eq!(undecodable, None, "row must decode in full");
    assert_eq!(rows.len(), 1, "exactly one auto-approved decision: {txt}");
    let d = &rows[0];
    assert!(d.chosen.is_some(), "chosen must be Some");
    assert!(!d.question.is_empty(), "question must be recorded");
    assert!(
        d.options.len() >= 2,
        "options must record the offered choices: {:?}",
        d.options
    );
    assert_eq!(d.options.get(d.recommend_index), d.chosen.as_ref());
    assert!(d.created_at > 0, "created_at must be set");
}

// ---------------------------------------------------------------- skill / comment prose

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn skill_text() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("skills/condukt/SKILL.md"))
        .expect("read condukt SKILL.md")
}

/// Phase 3 section: from `### Phase 3 —` up to (not including) `### Phase 3.5`.
fn phase3(skill: &str) -> String {
    let start = skill.find("### Phase 3 —").expect("Phase 3 heading");
    let end = skill.find("### Phase 3.5").expect("Phase 3.5 heading");
    assert!(start < end);
    skill[start..end].to_string()
}

#[test]
fn skill_phase3_calls_condukt_policy_agree() {
    let p3 = phase3(&skill_text());
    assert!(
        p3.contains("condukt policy agree"),
        "Phase 3 must contain the literal `condukt policy agree`"
    );
}

#[test]
fn skill_phase3_calls_agree_before_the_autonomy_check_branch() {
    let p3 = phase3(&skill_text());
    let a = p3
        .find("condukt policy agree")
        .expect("agree literal (see other test)");
    let c = p3
        .find("condukt state autonomy-check")
        .expect("autonomy-check literal still present");
    assert!(
        a < c,
        "agree must be called before the autonomy-check branch (A5)"
    );
}

#[test]
fn skill_phase3_falls_back_to_askuserquestion_on_exit_2_and_exit_3() {
    let p3 = phase3(&skill_text());
    let a = p3.find("condukt policy agree").expect("agree literal");
    let after = &p3[a..];
    let ok = after
        .lines()
        .any(|l| l.contains("exit 2") && l.contains("exit 3") && l.contains("AskUserQuestion"));
    assert!(
        ok,
        "one line after the agree call must route BOTH exit 2 and exit 3 to AskUserQuestion"
    );
    assert!(
        after.contains("block 理由"),
        "exit 3 must present the block reason to the human"
    );
}

#[test]
fn skill_phase3_keeps_approval_mention() {
    // autonomy_invariant.rs:874-876 requires `--approval` to survive.
    assert!(phase3(&skill_text()).contains("--approval"));
}

#[test]
fn skill_phase3_dry_run_stop_is_stated_after_agree_and_before_phase_3_5() {
    let p3 = phase3(&skill_text());
    let a = p3.find("condukt policy agree").expect("agree literal");
    let after = &p3[a..];
    assert!(
        after.lines().any(|l| l.contains("--dry-run")
            && l.contains("agree")
            && l.contains("resolved")
            && l.contains("停止")),
        "after the agree call, Phase 3 must state that --dry-run stops even when agree resolved"
    );
}

#[test]
fn skill_askuserquestion_line_count_is_unchanged() {
    // A6. Baseline measured 2026-12-12 at 7693851d3: `grep -c AskUserQuestion` = 25.
    let n = skill_text()
        .lines()
        .filter(|l| l.contains("AskUserQuestion"))
        .count();
    assert_eq!(n, 25, "agree must not add or remove AskUserQuestion lines");
}

fn normalized(s: &str) -> String {
    s.lines()
        .map(|l| {
            l.trim_start()
                .trim_start_matches("///")
                .trim_start_matches("//")
                .trim()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn policy_rs_docstring_no_longer_claims_non_autonomous_keeps_every_consent_prompt() {
    let t = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/policy.rs"))
        .unwrap();
    assert!(
        !normalized(&t).contains("a non-autonomous run keeps every consent prompt"),
        "stale prose (policy.rs ~:209) contradicts `agree` (A5)"
    );
}

#[test]
fn skill_no_longer_claims_consent_ask_always_appears_by_default() {
    let t = skill_text();
    assert!(
        !t.contains("既定では必ず合意 Ask が出る"),
        "stale SKILL prose (~:424-425) contradicts `agree` resolving Phase 3 consent unattended"
    );
}

#[test]
fn autonomy_invariant_degrade_legend_is_reanchored_to_agree() {
    // The implementer re-anchors comments under a check-test-weakening ack
    // line; this test only observes that the legend now names `agree`.
    let t = std::fs::read_to_string(repo_root().join("crates/condukt/tests/autonomy_invariant.rs"))
        .unwrap();
    let s = t.find("DEGRADE =").expect("DEGRADE legend");
    let e = t[s..].find("ESCALATE =").expect("ESCALATE legend") + s;
    assert!(
        normalized(&t[s..e]).contains("agree"),
        "DEGRADE legend must mention the Phase 3 `agree` path (:488 re-anchor)"
    );
}
