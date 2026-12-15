// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Autonomy stop-invariant machine checks (backlog task a66e4adb, DoD#5).
//!
//! Ground truth (established in the condukt SKILL Phase 3 work and restated
//! verbatim in `crates/fde/skills/loop/SKILL.md`, formerly `crates/flow/skills/flow/SKILL.md`):
//!
//!   When autonomy is ON, self-driving proceeds WITHOUT confirmation. Per the
//!   2026-11-21 flow ruling (re-anchored by user ruling 2026-12-12) the ONLY
//!   stop reason in `/flow` is the deterministic circuit breaker
//!   (`condukt circuit check`); a condukt **worker blocked** and **pivot** never
//!   stop the loop (re-inject; if unresolved, `backlog fail` with a reason and
//!   move on). The judgment framings (`--conflict`, `--untestable`,
//!   CLAUDE.md §2) are routed through `policy answer` and are not loop stops.
//!   `--dry-run` stops are invariant regardless of autonomy.
//!
//! REVISED 2026-08-07 by explicit user directive. The **deploy/push GATED
//! approval** used to be sanctioned stop (b): a human was asked "may I proceed?"
//! before every outward-facing side effect. The user withdrew that prompt —
//! "flow で実行したときは、今後すべて YES/NO の権限認可は行わず全て許諾したい。
//! blastguard とかで止められない限り。あと設計などで判断をもとめる場合の Ask は
//! うけいれる。" — so the axis that governs a prompt is no longer risk alone but
//! **what kind of question it is**:
//!
//!   - a **permission approval** ("may I proceed?", answer known to be yes) is
//!     pre-granted and self-answers, via the `--approval` framing flag;
//!   - a **judgment request** ("which should it be?", "is this right?") still
//!     asks the human, and deliberately does NOT carry `--approval`.
//!
//! What actually stops a dangerous action is therefore the DETERMINISTIC gate
//! layer — blastguard / donegate / the pre-commit and pre-push
//! hooks — plus the policy engine's own `block` verdict, which `--approval`
//! cannot relax. Section 1d pins those guardrails at the binary boundary; this
//! file is the reason a future edit cannot quietly widen the grant.
//!
//! This file mechanically enforces that invariant from two angles:
//!
//!   1. CODE CONTRACT (the parts that live in Rust). We drive the real `condukt`
//!      binary and assert:
//!        - `condukt state autonomy-check` returns the exact JSON + exit-code
//!          contract that every skill branches on (true/false/missing/env).
//!        - `class:"gated"` tasks are NEVER placed into an auto-run batch by
//!          `condukt schedule` — the code-level backbone of the GATED stop.
//!
//!   2. SKILL AUDIT (the parts that live in SKILL.md, which cargo cannot execute).
//!      We scan every `crates/*/skills/**` and `crates/*/agents/**` markdown file,
//!      count each `AskUserQuestion` occurrence, and assert the live set equals a
//!      frozen ALLOWLIST (see `ASK_ALLOWLIST` for the per-file rationale). Adding a
//!      NEW `AskUserQuestion` prompt anywhere — or deleting an audited one — changes
//!      a count and turns this test RED, forcing a human to re-audit whether the new
//!      prompt is (a) a permission approval that should be pre-granted via
//!      `--approval`, (b) a sanctioned worker-blocked stop, or (c) another genuine
//!      judgment request. We additionally pin the ground-truth prose (the invariant
//!      statement, the autonomy switch, the residual stops, and the `--approval`
//!      framing) so it cannot be silently weakened — or silently widened.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn condukt_bin() -> &'static str {
    env!("CARGO_BIN_EXE_condukt")
}

/// Repo root = `<manifest>/../..` (manifest dir is `crates/condukt`).
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/condukt has a repo root two levels up")
        .to_path_buf()
}

// ---------------------------------------------------------------------------
// 1. CODE CONTRACT: `condukt state autonomy-check`
// ---------------------------------------------------------------------------
//
// Every skill (condukt/flow/scout) branches on exactly this contract to decide
// whether to skip a human gate. If the contract drifts, autonomy either fails
// open (silently skipping gates when it should not) or fails closed (never
// autonomous). Both break the invariant, so we pin it here.

/// Run `condukt state autonomy-check` with a controlled HOME (so it reads a
/// throwaway `~/.condukt/config.toml`, never the developer's real one) and an
/// explicit `CONDUKT_AUTONOMOUS` env state. Returns (exit_code, trimmed stdout).
fn run_autonomy_check(home: &Path, autonomous_env: Option<&str>) -> (i32, String) {
    let mut cmd = Command::new(condukt_bin());
    harness_core::git_env::scrub(&mut cmd);
    cmd.args(["state", "autonomy-check"]).env("HOME", home);
    match autonomous_env {
        Some(v) => {
            cmd.env("CONDUKT_AUTONOMOUS", v);
        }
        None => {
            cmd.env_remove("CONDUKT_AUTONOMOUS");
        }
    }
    let out = cmd.output().expect("condukt binary should run");
    let code = out.status.code().expect("process exits with a code");
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (code, stdout)
}

fn write_config(home: &Path, body: &str) {
    let dir = home.join(".condukt");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("config.toml"), body).unwrap();
}

#[test]
fn autonomy_check_true_config_exits_zero_and_prints_true() {
    let tmp = tempfile::tempdir().unwrap();
    write_config(tmp.path(), "autonomous = true\n");
    let (code, out) = run_autonomy_check(tmp.path(), None);
    assert_eq!(code, 0, "autonomous=true must exit 0 (skip the gate)");
    assert_eq!(out, r#"{"autonomous":true}"#, "exact JSON contract");
}

#[test]
fn autonomy_check_false_config_exits_one_and_prints_false() {
    let tmp = tempfile::tempdir().unwrap();
    write_config(tmp.path(), "autonomous = false\n");
    let (code, out) = run_autonomy_check(tmp.path(), None);
    assert_eq!(code, 1, "autonomous=false must exit 1 (keep the gate)");
    assert_eq!(out, r#"{"autonomous":false}"#);
}

#[test]
fn autonomy_check_missing_config_defaults_to_not_autonomous() {
    // No ~/.condukt at all: the safe default is NON-autonomous (gate stays on).
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_autonomy_check(tmp.path(), None);
    assert_eq!(code, 1, "missing config must fail closed (exit 1)");
    assert_eq!(out, r#"{"autonomous":false}"#);
}

#[test]
fn autonomy_check_env_override_turns_it_on() {
    // Env override with no config file present -> autonomous.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_autonomy_check(tmp.path(), Some("1"));
    assert_eq!(code, 0);
    assert_eq!(out, r#"{"autonomous":true}"#);
}

#[test]
fn autonomy_check_env_false_overrides_config_true() {
    // Precedence: env is applied AFTER the file, so CONDUKT_AUTONOMOUS=0 wins
    // over `autonomous = true` in config -> gate stays on. This guards against a
    // "sticky autonomy" bug where the switch could not be turned back off.
    let tmp = tempfile::tempdir().unwrap();
    write_config(tmp.path(), "autonomous = true\n");
    let (code, out) = run_autonomy_check(tmp.path(), Some("0"));
    assert_eq!(code, 1, "env=0 must override config true");
    assert_eq!(out, r#"{"autonomous":false}"#);
}

// ---------------------------------------------------------------------------
// 1b. CODE CONTRACT: GATED tasks are never auto-scheduled
// ---------------------------------------------------------------------------
//
// The GATED carve-out has a code backbone that OUTLIVES the 2026-08-07 move of
// its human approval to `--approval`: `condukt schedule` must route every
// `class:"gated"` task into the `gated` list and NEVER into a parallel batch.
// Pre-granting the *approval* did not pre-grant the *execution* — a gated task
// still leaves the batch and still has to clear `condukt gate check`, whose
// blastguard classification is what actually decides. This is the concrete form
// of "止めるのは人間の Yes/No ではなく deterministic gate の側", so if this
// assertion ever goes red the standing grant has widened into something the
// user did not authorize.

#[test]
fn gated_task_is_isolated_and_never_batched() {
    let tmp = tempfile::tempdir().unwrap();
    let dec = r#"{"goal":"g","tasks":[
        {"id":"work","touched_files":["src/a.rs"],"class":"parallel","commands":[]},
        {"id":"deploy","touched_files":["deploy.sh"],"class":"gated"}
    ]}"#;
    let f = tmp.path().join("dec.json");
    std::fs::write(&f, dec).unwrap();

    let out = harness_core::git_env::scrub(&mut Command::new(condukt_bin()))
        .args(["schedule", "--file"])
        .arg(&f)
        .env("HOME", tmp.path())
        .output()
        .expect("condukt schedule should run");
    assert!(
        out.status.success(),
        "schedule failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let v: serde_json::Value = serde_json::from_slice(&out.stdout).expect("schedule emits JSON");

    let gated: Vec<&str> = v["gated"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert!(
        gated.contains(&"deploy"),
        "gated task must land in the `gated` list; got {gated:?}"
    );

    // The gated task must appear in NO batch (never auto-run under autonomy).
    for batch in v["batches"].as_array().unwrap() {
        for id in batch["parallel"].as_array().unwrap() {
            assert_ne!(
                id.as_str().unwrap(),
                "deploy",
                "a GATED task must never be placed in an auto-run batch"
            );
        }
    }

    // Sanity: the ordinary parallel task IS scheduled, so the check above is not
    // vacuously true because nothing was batched.
    let batched: Vec<&str> = v["batches"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|b| b["parallel"].as_array().unwrap())
        .map(|x| x.as_str().unwrap())
        .collect();
    assert!(
        batched.contains(&"work"),
        "the non-gated task should be batched; got {batched:?}"
    );
}

// ---------------------------------------------------------------------------
// 1c. CODE CONTRACT: `policy answer --untestable` never self-answers
// ---------------------------------------------------------------------------
//
// The §2 "untestable -> must ask a human" gate: an untestable decision may
// ONLY escalate or block (exactly like the existing `--conflict` clamp), so
// even an input that would otherwise self-answer `auto` must fall through to
// a real AskUserQuestion once framed `--untestable`.

/// Run `condukt policy answer` on a fixed trivially-safe-and-reversible input
/// (low risk / high reversibility / high confidence — the case `decide` Autos)
/// with or without `--untestable`. Returns (exit_code, trimmed stdout).
fn run_policy_answer_untestable(dir: &Path, untestable: bool) -> (i32, String) {
    let mut cmd = Command::new(condukt_bin());
    harness_core::git_env::scrub(&mut cmd);
    cmd.args([
        "policy",
        "answer",
        "--risk",
        "low",
        "--reversible",
        "high",
        "--confidence",
        "high",
        "--question",
        "Proceed with the untestable step?",
        "--option",
        "yes",
        "--option",
        "no",
        "--recommend",
        "0",
        "--journal-dir",
    ])
    .arg(dir)
    .env("HOME", dir);
    if untestable {
        cmd.arg("--untestable");
    }
    let out = cmd.output().expect("condukt policy answer should run");
    let code = out.status.code().expect("process exits with a code");
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (code, stdout)
}

#[test]
fn policy_answer_without_untestable_self_answers_the_safe_case() {
    // Baseline: absent --untestable, this trivially-safe input self-answers
    // `auto`. Proves the next test isn't vacuous — the flag is what changes
    // this outcome, not the input itself.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_policy_answer_untestable(tmp.path(), false);
    assert_eq!(code, 0, "baseline must self-answer auto; got {out:?}");
    assert!(out.contains("\"answered\":true"), "got {out:?}");
}

#[test]
fn policy_answer_untestable_clamps_auto_to_escalate_never_self_answers() {
    // The SAME input that self-answers above must fall through to a human
    // once framed --untestable (auto -> escalate), exactly like the existing
    // --conflict clamp: never self-answered, never journaled.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_policy_answer_untestable(tmp.path(), true);
    assert_eq!(code, 2, "--untestable must escalate (exit 2); got {out:?}");
    assert_eq!(
        out, r#"{"answered":false,"policy":"escalate"}"#,
        "must print the escalate JSON shape, never self-answer"
    );
    assert_journaled_but_not_self_answered(tmp.path(), "escalate");
}

// ---------------------------------------------------------------------------
// 1d. CODE CONTRACT: `policy answer --approval` self-answers, but only when
//     autonomous, and never relaxes a `block`
// ---------------------------------------------------------------------------
//
// The 2026-08-07 standing grant: a YES/NO permission gate stops prompting while
// self-driving. `--approval` is the ONLY downward clamp in the policy engine, so
// its three guardrails are pinned here at the binary boundary:
//   (i)   autonomous + escalate-shaped input -> self-answers `auto`,
//   (ii)  NON-autonomous -> completely inert, still escalates,
//   (iii) a `block` verdict is never relaxed, autonomous or not,
//   (iv)  --untestable (a raising clamp) beats --approval.
// Each asserts the EXACT stdout JSON, not just the exit code: a clap error on an
// old binary also exits 2, so an exit-code-only assertion would pass vacuously
// against a build that has never heard of `--approval`.

/// Run `condukt policy answer` on a caller-chosen risk/reversibility triple with
/// a controlled HOME and explicit `CONDUKT_AUTONOMOUS`. Returns (exit, stdout).
fn run_policy_answer_approval(
    dir: &Path,
    risk: &str,
    reversible: &str,
    confidence: &str,
    autonomous: bool,
    extra: &[&str],
) -> (i32, String) {
    let mut cmd = Command::new(condukt_bin());
    harness_core::git_env::scrub(&mut cmd);
    cmd.args([
        "policy",
        "answer",
        "--risk",
        risk,
        "--reversible",
        reversible,
        "--confidence",
        confidence,
        "--question",
        "Proceed with the deploy?",
        "--option",
        "yes",
        "--option",
        "no",
        "--recommend",
        "0",
        "--journal-dir",
    ])
    .arg(dir)
    .env("HOME", dir)
    .env("CONDUKT_AUTONOMOUS", if autonomous { "1" } else { "0" });
    cmd.args(extra);
    let out = cmd.output().expect("condukt policy answer should run");
    let code = out.status.code().expect("process exits with a code");
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (code, stdout)
}

#[test]
fn policy_answer_baseline_escalates_the_ambiguous_middle() {
    // Non-vacuity anchor: WITHOUT --approval, the ambiguous middle escalates
    // even when autonomous. So the next test's `auto` is caused by the flag,
    // not by the input already being safe.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) =
        run_policy_answer_approval(tmp.path(), "medium", "medium", "medium", true, &[]);
    assert_eq!(code, 2, "baseline must escalate; got {out:?}");
    assert_eq!(out, r#"{"answered":false,"policy":"escalate"}"#);
}

#[test]
fn policy_answer_approval_self_answers_when_autonomous() {
    // The standing grant in action: the same input that escalates above
    // self-answers once framed as a permission approval.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_policy_answer_approval(
        tmp.path(),
        "medium",
        "medium",
        "medium",
        true,
        &["--approval"],
    );
    assert_eq!(
        code, 0,
        "--approval must self-answer under autonomy; got {out:?}"
    );
    assert!(
        out.contains(r#""answered":true"#) && out.contains(r#""policy":"auto""#),
        "must print the auto self-answer JSON; got {out:?}"
    );
    // The gate is answered ON THE RECORD, not deleted: every auto-granted
    // approval lands in the audit trail `condukt policy answers` reads.
    assert!(
        tmp.path().join("gate-decisions.jsonl").exists(),
        "an auto-granted approval must be journaled for audit"
    );
}

#[test]
fn policy_answer_approval_is_inert_when_not_autonomous() {
    // `policy answer --approval` stays escalate outside autonomous mode. This
    // condition lives in the BINARY, so a skill cannot lose its prompt by
    // forgetting to check autonomy first. (Phase 3 plan consent is separate:
    // `condukt policy agree` resolves it independent of autonomy, per user
    // ruling 2026-12-12 A5; this test concerns only `policy answer`.)
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_policy_answer_approval(
        tmp.path(),
        "medium",
        "medium",
        "medium",
        false,
        &["--approval"],
    );
    assert_eq!(
        code, 2,
        "--approval must be inert when not autonomous; got {out:?}"
    );
    assert_eq!(
        out, r#"{"answered":false,"policy":"escalate"}"#,
        "must print the escalate JSON (an exact match also rules out a clap error)"
    );
    assert_journaled_but_not_self_answered(tmp.path(), "escalate");
}

#[test]
fn policy_answer_approval_never_relaxes_the_irreversible_block() {
    // The one thing the standing grant does NOT cover. High risk + irreversible
    // hard-blocks even when autonomous and explicitly framed as an approval:
    // "stop asking me for permission" is not consent to a catastrophe.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) =
        run_policy_answer_approval(tmp.path(), "high", "low", "high", true, &["--approval"]);
    assert_eq!(code, 3, "a block must survive --approval; got {out:?}");
    assert_eq!(out, r#"{"answered":false,"policy":"block"}"#);
    assert_journaled_but_not_self_answered(tmp.path(), "block");
}

#[test]
fn policy_answer_untestable_beats_approval() {
    // Precedence: the raising clamps win. §2's "untestable -> ask a human" gate
    // is NOT covered by a standing permission grant, so passing both flags
    // escalates rather than self-answering.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_policy_answer_approval(
        tmp.path(),
        "low",
        "high",
        "high",
        true,
        &["--approval", "--untestable"],
    );
    assert_eq!(code, 2, "--untestable must beat --approval; got {out:?}");
    assert_eq!(out, r#"{"answered":false,"policy":"escalate"}"#);
}

#[test]
fn policy_answer_conflict_beats_approval() {
    // Same precedence for merge-conflict resolution: an auto pick-a-side is
    // last-writer-wins, and a permission grant does not authorize it.
    let tmp = tempfile::tempdir().unwrap();
    let (code, out) = run_policy_answer_approval(
        tmp.path(),
        "low",
        "high",
        "high",
        true,
        &["--approval", "--conflict"],
    );
    assert_eq!(code, 2, "--conflict must beat --approval; got {out:?}");
    assert_eq!(out, r#"{"answered":false,"policy":"escalate"}"#);
}

// ---------------------------------------------------------------------------
// 2. SKILL AUDIT: freeze the set of `AskUserQuestion` sites
// ---------------------------------------------------------------------------

/// Frozen allowlist: (path relative to `crates/`, exact number of lines that
/// mention `AskUserQuestion`). This is the machine-checked audit result. Every
/// occurrence was reviewed and falls into one of the categories below; the
/// count freeze means a NEW prompt (or a deletion) forces this list — and thus
/// the audit — to be revisited before the test goes green again.
///
/// Category legend used in the per-file notes:
///   HDR   = `allowed-tools:` front-matter (declares the tool, not a prompt).
///   PROSE = invariant text / heading that names the tool but does not prompt.
///   DEGRADE = a prompt the skill routes through `condukt policy answer` under
///             autonomy (task 98be79b2): an `auto` verdict self-answers it with
///             the recommended option (no prompt, journaled to
///             `gate-decisions.jsonl`), while an `escalate` verdict — or the
///             fail-safe fallback (invalid input / an old binary whose missing
///             `answer` subcommand yields clap exit 2) — re-emits the prompt.
///             Under `condukt state autonomy-check` exit 1 (non-autonomous) it
///             fires as before. Invariant-compatible: routine gates auto-answer,
///             genuine-judgment ones escalate. (The condukt Phase 3 plan consent
///             is the exception: it is first offered to `condukt policy agree`,
///             which resolves it in any mode when every action routes to
///             Proceed; only its exit 2 / exit 3 reach the AskUserQuestion.)
///   ESCALATE = a gate deliberately routed to the `escalate` verdict (low
///             confidence / higher risk) so it re-Asks even under autonomy — the
///             retained 質疑 channel (e.g. flow `pivot`).
///   BLOCKED = the sanctioned (a) worker-blocked stop (fires under autonomy: OK).
///   GATED   = the sanctioned (b) deploy/push GATED approval (fires: OK).
///   HOTL    = a human-in-the-loop prompt on a manually-invoked / non-autonomy
///             path (compass reorientation, tdd authoring, hypothesis arg,
///             condukt manual `cancel`/resume selection, issue discovery). These
///             live OUTSIDE the scout/condukt/flow self-driving loop, so the
///             two-stop invariant does not govern them; they are pinned here
///             only so a NEW prompt cannot sneak in unaudited.
///
/// condukt SKILL (25): HDR x1 + PROSE x4 (invariant #1 now documents the
///   policy-answer routing contract — auto self-answers / escalate re-Asks /
///   block refuses — spanning several lines, plus the Phase 3 heading) + DEGRADE
///   (Phase 3 agreement routed through `condukt policy answer` with
///   schedule-derived risk/confidence: auto skips the prompt, escalate/fallback
///   re-emits it; the confidence gate rides on it) + BLOCKED x1 (worker
///   `blocked` escalation) + GATED context (conflict-check safety stop x3) +
///   ESCALATE x1 (Phase 6 RUN-POLICY `ask_human` verdict: the deterministic gate
///   defers to a human — naming `AskUserQuestion` as the channel — when there is
///   no trustworthy automated signal; an invariant-compatible escalation of a
///   genuine no-signal decision, NOT a new autonomous self-driving stop) + HOTL
///   (resume x2, issue discovery x2, open_questions x1, manual cancel x1, curate
///   promote x2 — a manual "eval golden 化しますか?" confirmation before writing
///   a verified run into the curate dataset; out-of-loop, not a self-driving stop).
///
///   The 24th and 25th arrived with the CLAUDE.md §2 untestable gate (backlog
///   44d5af11, audited 2026-09-13): the `escalate` branch and the fail-safe
///   fallback branch of the `condukt policy answer --untestable` invocation in
///   invariant #1. Same shape as the DEGRADE rows above — except the verdict is
///   pinned to `escalate` by the flag rather than derived — so it classifies as
///   ESCALATE, category (c), a genuine judgment request: "may this proceed when
///   we cannot measure whether it is right?" is precisely the decision §2
///   forbids self-answering. `--untestable` is the UPWARD clamp (auto ->
///   escalate) and beats `--approval` (see 1d below), so this stop cannot be
///   clamped away; the skill is instructed never to pair the two, which
///   `crates/integration-tests/tests/untestable_gate_wiring.rs` checks as text.
///   This IS a new residual stop and is deliberate: a decision that cannot be
///   tested has no automated signal to defer to, so the only honest verdict is
///   to hand it to a human. Nothing was removed to make room for it.
/// flow SKILL (15): HDR x1 + PROSE (Step 0.5 documents the policy-answer routing
///   contract: the autonomy switch plus the exit 0/2/3 branches that name
///   `AskUserQuestion` on escalate/fallback) + DEGRADE (lock gate, 3-failure —
///   auto self-answers, escalate/fallback re-Asks) + ESCALATE (pivot: routed to
///   `escalate` as a genuine strategic-judgment 質疑) + OBITUARY x1 (see below).
///   flow states the residual-stops invariant literally (see prose pin below).
///
///   The 11th is an OBITUARY, audited 2026-09-07 (backlog 3214f55b). The count
///   went 10 -> 11 at `5289312f` ("backlog を /flow・/backlog で処理させる促しを
///   全廃する"), whose diff against this file is a SINGLE added line:
///
///       「開いている仕事があれば AskUserQuestion で `/flow` を確認せよ」というディレクティブを
///
///   That line QUOTES a directive the same commit ABOLISHED, inside prose whose
///   next sentence is 「2026-08-20 にユーザーの指示で廃止した」. It adds no prompt
///   site: the thing it names no longer exists. So the re-audit this test forces
///   resolves to none of (a) permission approval, (b) worker-blocked stop, or
///   (c) genuine judgment request — it is (d) a historical citation.
///
///   The count is raised rather than the counter taught to skip quotations. A
///   grep that tries to tell a live prompt from a mention would have to model
///   prose, and every case it got wrong would go the permissive way: a real new
///   stop phrased narratively would stop turning this test red, and the freeze
///   would rot silently. Counting every occurrence keeps the detector dumb and
///   total; the cost is exactly this — an occasional human audit that concludes
///   "not a prompt", recorded here so the next reader does not redo it.
///
///   The 12th and 13th arrived with the spec-gap divert gate (Step 3-1.5,
///   specs/spec-loop.toml R4), audited 2026-09-07. Both are PROHIBITIONS naming
///   the tool in order to forbid it — the gate's heading ("素の
///   `AskUserQuestion` は使わない") and the sentence that bans emitting one
///   outside the `condukt policy answer` shim. Neither is a call site: the gate
///   reaches a human only through Step 0.5's `escalate` branch, whose own
///   occurrences were already counted above.
///
///   The gate itself IS a new residual stop, and that is deliberate rather than
///   an oversight this allowlist is papering over. It is category (c), a genuine
///   judgment request: "may this task be implemented with no canon governing
///   it?" is a design decision, and R4's acceptance fixes its profile at
///   risk medium / reversible high / confidence low — the same profile as
///   `pivot`, which is escalate. Giving it `--approval` would clamp it to auto
///   and delete exactly the judgment it exists to ask for. flow's own
///   residual-stops prose was widened in the same commit to name it (d), so the
///   skill does not describe a set of stops smaller than the one it implements.
///
///   The 14th and 15th arrived with `d6ee8110` (user ruling 2026-09-23: backlog
///   before charter; when the backlog yields nothing, /flow re-carves the
///   charter in place instead of pointing at /compass). They are the carve's
///   one-question-at-a-time prompt in 3-1 step 3 and the sentence keeping it
///   ("この carve 中の `AskUserQuestion` は残す"). Human ruling 2026-10-01
///   (backlog `ec878b2a`): ACCEPTED as category (c), genuine judgment requests
///   that remain even in autonomous mode — carving the charter decides WHAT the
///   goal is, which is the human's call; what was automated is only the act of
///   going to the charter. They are not given `--approval`. flow's
///   residual-stops prose and Step 0.5 table were widened in the same commit
///   that raised this count, so the skill names this stop too.
/// scout SKILL (10): HDR x1 + PROSE x1 (invariant) + heading x1 + DEGRADE (Phase 4
///   selection routed through `condukt policy answer`: auto adopts top-N,
///   escalate/fallback re-emits the multiSelect prompt; plus auto-handoff and
///   the hard-rule prose) — all skipped/answered under autonomy — plus ESCALATE
///   x2 (backlog 44d5af11, audited 2026-09-13: the `escalate` and fail-safe
///   fallback branches of the `--untestable` invocation). Scout's selection gate
///   is reversible and stays auto BY DESIGN, which is exactly why the untestable
///   case needed separating out: a finding whose effect cannot be measured was
///   riding that same permissive path. Category (c), identical rationale to the
///   condukt rows above; a new residual stop, deliberately.
///   Lowered 10 -> 4 on 2026-11-13 (user ruling 「起票しますか?というのはもう
///   聞かないこと。実証されたら起票、そうでないなら破棄。それは自動で実行していく
///   こと。それを仕組みとしていれて」): the Phase 4 selection prompt, its policy-
///   answer escalate/fallback lines, the `--untestable` escalate/fallback lines
///   and the hard-rule prose about skipping that prompt were all FILING asks and
///   are gone — every Phase-3 candidate is filed iff `backlog add --repro-test`
///   observes a reproduction, otherwise discarded and listed. The 4 remaining
///   lines: HDR x1 (allowed-tools), PROSE x2 (invariant 4 and Phase 4 both
///   PROHIBIT the selection prompt — not call sites), and the Phase 6
///   auto-handoff line (the non-filing `/flow` proposal, skipped under autonomy).
/// overwatch SKILL (2): PROSE x1 (the prohibition "制御コマンド（pause / resume /
///   reassign / reap / end）は AskUserQuestion で確認せずに実行しない。") + heading x1
///   (the control-command section heading). Was 7 (heading + 5 per-command
///   "HOTL gate" lines + 1 summary line) until ce76ce72 consolidated the five
///   per-command gates and the summary into that one prohibition, which covers
///   the same five commands; re-audited: no command lost its confirmation and no
///   Ask site existed for any other command. overwatch is a manual
///   cross-session control/monitoring surface (its `allowed-tools` has NO Task
///   tool, so it cannot drive the scout/condukt/flow autonomy loop at all); these
///   are out-of-loop human-control prompts, so the two-stop invariant does not
///   govern them — pinned only so a NEW prompt cannot sneak in unaudited.
/// compass SKILL (3): HDR (L5) + PROSE (L17) + HOTL (L52). compass is a human
///   reorientation layer, not part of the autonomy self-driving loop.
/// tdd SKILL (1): HOTL (L39, optional confirmation while authoring a test).
/// hypothesis add SKILL (1): HOTL (L14, prompt for a missing argument).
/// sitecraft SKILL (12): arrived with f87de40b unregistered (main was red);
///   audited 2026-11-01 at 4 sites. PROSE x1 (L23, the ban on filling an
///   unanswered question with a default) + HOTL x3 (L32 purpose, then-L68 an
///   unanswered `decide` question, then-L109 framework choice). All are judgment
///   requests about WHAT site to build, never permission approvals; sitecraft is
///   a human-driven build surface, not part of the scout/condukt/flow autonomy
///   loop (none of the flow / condukt / scout skills reference it).
///
///   Re-audited 2026-11-04 at 12 sites (backlog 81c41b1b, GH #1521): eight
///   arrived unregistered with f9487476 / 69c4828b / 564ec9b9 (sitecraft 0.1.6,
///   0.1.9, 0.1.10). Earlier sites moved: the `decide next` prompt is now L97
///   and the framework choice L159. Current lines:
///   PROSE x2 — L23 (as above); L137 (`reuse: unconfirmed` is not permission to
///   reuse: "上の AskUserQuestion で確認するまで先へ進まない" refers back to the
///   L129 prompt and adds no prompt of its own).
///   HOTL x8, category (c) genuine judgment requests about what to build —
///   L32 purpose; L65 a relevant capability's how / done_when ("LLM が決めない"
///   — the LLM proposes, the user decides); L85 the capability probe result,
///   and on infeasible / undetermined the choice between preparing the
///   environment and changing how / verify; L97 the `decide next` question loop;
///   L107 `decide check` exit 1 (unanswered questions / V1-V5 rule violations
///   confirmed and re-recorded); L109 a domain-vs-catalog answer inconsistency
///   the binary cannot judge, which must not be resolved by LLM judgment;
///   L129 whether an existing same-name plugin fits this purpose
///   (`--confirm-fit yes|no` — yes/no in form but a fit judgment, not a
///   permission to proceed; the LLM is forbidden to self-answer it); L159
///   framework choice (Vite default, others only if the user picks them).
///   BLOCKED-style stop x1 — L253: after the same `stuck` fingerprint persists
///   three more times on the target-app side, stop looping and hand the
///   isolation record to the user (the sitecraft analogue of (a)).
///   GATED-style approval x1 — L255: `waiting-human` asks the human to run
///   `sitecraft trust`, which records approval of commands the Stop gate and
///   `serve start` will execute. It is human-only by design (the LLM must never
///   run `sitecraft trust`; untrusted config makes `serve start` exit 2 and the
///   gate block), so it is the sitecraft analogue of (b), not a rubber stamp
///   an autonomous loop could skip. It sits in sitecraft's own human-invoked
///   build loop (Phase 8-10), outside scout/condukt/flow.
/// fde SKILL (4): arrived with a67ac4f4 / cfbf12ca unregistered (main was red,
///   backlog 81c41b1b); audited 2026-11-04. HDR x2 (L3 the `description`
///   naming the ratification prompt, L5 `allowed-tools`) + HOTL x1 (section
///   (b) step 1: "この仕様で批准するか / どこを直すか" — the spec ratification) +
///   PROSE x1 (step 3: `fde ratify` is run by the human only after an explicit
///   approval obtained through that prompt). The ratification is human-only by
///   user ruling 2026-11-03: category (c), a genuine judgment request ("is this
///   inferred spec right?") that must ESCALATE and never be auto-answered —
///   the SKILL itself says 自律モード・`condukt policy answer` でも escalate 扱い,
///   and the fde PreToolUse gate denies a model-run `fde ratify` mechanically.
///   It is deliberately NOT routed through `condukt policy answer` (whose auto
///   verdict could answer it) and carries no `--approval`. A new residual stop,
///   deliberately; fde is a human-driven engagement surface.
/// refactor SKILL (1): arrived with 7fc5d42e unregistered (main was red, GH
///   #1524 / backlog fd2d2362); audited 2026-11-04. HDR x1 (L5
///   `allowed-tools`). The skill body never names the tool; its only stop is
///   L18 "Exit 2 is never a pass: stop, report the output verbatim, and ask."
///   — an undetermined-proof escalation (category (c), cannot-determine goes to
///   a human), not a permission approval. refactor is a manually invoked
///   pay-down surface, not part of the scout/condukt/flow loop.
const ASK_ALLOWLIST: &[(&str, usize)] = &[
    ("compass/skills/compass/SKILL.md", 3),
    ("condukt/skills/condukt/SKILL.md", 25),
    // fde: 4 -> 11 (S6 ruling 2026-12-11), then 11 -> 10 re-audited 2026-12-13 with
    // count_asks (lines containing the tool name) after e40468e12 abolished the final
    // confirmation [fde-accept] (ruling S7: final confirmation delegated to the AI, human
    // reviews after the fact). Per line of crates/fde/skills/fde/SKILL.md:
    //   L3   PROSE  front-matter `description` naming the human ratify prompt.
    //   L5   HDR    `allowed-tools:` declares the tool, not a prompt.
    //   L44  GATE   permission to register (`fde begin`): genuine permission gate.
    //   L70  PROSE  states that asking mid-way is permitted; not itself a prompt.
    //   L155 GATE   `fde forget` with evidence / other project
    //               (irreversible deletion; marker [fde-forget]).
    //   L163 GATE   ratify of `ratify = "human"` targets (human-only by S6).
    //   L168 GATE   per-item (each requirement/assumption id) ratify.
    //   L225 GATE   irreversible / external-spec / undeterminable judgment only.
    //   L394 PROSE  list of the only allowed stops; restates the L163 ratify gate.
    //   L419 GATE   forget [fde-forget] (選択肢 削除する / 残す).
    // 6 GATE + 3 PROSE + 1 HDR = 10; every GATE is a judgment/permission gate that
    // is human-only or irreversible, none is a routine approval an autonomous loop skips.
    ("fde/skills/fde/SKILL.md", 10),
    // 15 -> 14: re-counted 2026-12-12 with count_asks. Remaining lines: HDR (L5), prose/fallback
    // mentions, the lock gate (L179), the non-autonomous pivot ask (L591). The removed line was
    // NOT individually identified (flow 2026-11-21 circuit-breaker-only ruling).
    // flow: 14 -> 0 (stage-3 piece 14, re-audited 2026-12-14): the former crates/flow/skills/flow/SKILL.md (deleted 2026-12-16)
    // was a 20-line shim naming no AskUserQuestion; the loop moved to fde/skills/loop.
    // fde loop (/fde:loop): 0 -> 7, audited 2026-12-14 with count_asks (lines containing the
    // tool name), per line of crates/fde/skills/loop/SKILL.md:
    //   L5   HDR      `allowed-tools:` declares the tool, not a prompt.
    //   L47  PROSE    Step 0.5 intro: asks are resolved by `--resolve` under autonomy.
    //   L60  FALLBACK non-autonomous (autonomy-check exit 1): ask at every gate.
    //   L74  FALLBACK shell comment: escalate (exit 2) is returned only when non-autonomous.
    //   L75  FALLBACK shell comment: undetermined -> reject when autonomous, ask only when not.
    //   L88  FALLBACK states AskUserQuestion is allowed ONLY as the non-autonomous fallback.
    //   L183 GATE     human ratify for `ratify = "human"` targets only (human-only gate).
    // 1 HDR + 1 PROSE + 4 FALLBACK + 1 GATE = 7; no line tells the model to Ask in autonomous mode.
    ("fde/skills/loop/SKILL.md", 7),
    ("hypothesis/skills/add/SKILL.md", 1),
    // ce76ce72: five per-command HOTL gates consolidated into one prohibition
    // covering the same five commands (pause/resume/reassign/reap/end).
    ("overwatch/skills/overwatch/SKILL.md", 2),
    // fd2d2362: allowed-tools header only; manual pay-down surface.
    ("refactor/skills/refactor/SKILL.md", 1),
    ("scout/skills/scout/SKILL.md", 4),
    // 81c41b1b: re-audited 2026-11-04; 12 sites, all HOTL/PROSE/BLOCKED/GATED-style.
    ("sitecraft/skills/sitecraft/SKILL.md", 12),
    ("tdd/skills/tdd/SKILL.md", 1),
];

/// Recursively collect `*.md` files under `dir` into `out`.
fn collect_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            collect_md(&p, out);
        } else if p.extension().is_some_and(|e| e == "md") {
            out.push(p);
        }
    }
}

/// All skill/agent markdown across every crate: `crates/*/skills/**` and
/// `crates/*/agents/**`.
fn all_skill_and_agent_md(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let crates = root.join("crates");
    for entry in std::fs::read_dir(&crates).unwrap().flatten() {
        let cdir = entry.path();
        if !cdir.is_dir() {
            continue;
        }
        for sub in ["skills", "agents"] {
            collect_md(&cdir.join(sub), &mut out);
        }
    }
    out.sort();
    out
}

fn count_asks(content: &str) -> usize {
    content
        .lines()
        .filter(|l| l.contains("AskUserQuestion"))
        .count()
}

/// The core audit: the live set of `AskUserQuestion` sites must exactly equal
/// the frozen allowlist. A new prompt (in any existing or new skill/agent md)
/// or a deleted one breaks this and forces a re-audit.
#[test]
fn askuserquestion_sites_match_frozen_allowlist() {
    let root = repo_root();
    let crates_dir = root.join("crates");

    // Live map: rel-path -> count, for every file that has >=1 occurrence.
    let mut live: BTreeMap<String, usize> = BTreeMap::new();
    for path in all_skill_and_agent_md(&root) {
        let content = std::fs::read_to_string(&path).unwrap();
        let n = count_asks(&content);
        if n > 0 {
            let rel = path
                .strip_prefix(&crates_dir)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            live.insert(rel, n);
        }
    }

    let expected: BTreeMap<String, usize> = ASK_ALLOWLIST
        .iter()
        .map(|(p, n)| ((*p).to_string(), *n))
        .collect();

    // Direction 1: nothing new/unaudited appeared, and no count grew/shrank.
    for (path, n) in &live {
        match expected.get(path) {
            None => panic!(
                "unaudited AskUserQuestion site(s) in `{path}` ({n} occurrence(s)).\n\
                 Every prompt must be one of: DEGRADE (skipped when `condukt state \
                 autonomy-check` exits 0), a sanctioned worker-blocked stop, a \
                 sanctioned deploy/push GATED approval, or an out-of-loop HOTL \
                 prompt. Classify it, then add `(\"{path}\", {n})` to ASK_ALLOWLIST \
                 with a rationale note."
            ),
            Some(exp) => assert_eq!(
                n, exp,
                "AskUserQuestion count changed in `{path}` (allowlist {exp}, found {n}). \
                 Re-audit the new/removed prompt against the two-stop invariant, then \
                 update ASK_ALLOWLIST."
            ),
        }
    }

    // Direction 2: every allowlisted site still exists (deletion also re-audits).
    for (path, exp) in &expected {
        let got = live.get(path).copied().unwrap_or(0);
        assert_eq!(
            got, *exp,
            "allowlisted AskUserQuestion site(s) missing from `{path}` \
             (expected {exp}, found {got}). If this prompt was intentionally \
             removed, update ASK_ALLOWLIST."
        );
    }
}

/// Pin the ground-truth prose so the invariant statement itself cannot be
/// silently deleted or weakened. If any of these anchors disappears, the audit
/// above would still pass on counts, so we assert them explicitly here.
#[test]
fn invariant_prose_anchors_are_present() {
    let root = repo_root();
    let read = |rel: &str| std::fs::read_to_string(root.join("crates").join(rel)).unwrap();

    // (i) The three self-driving loop skills all branch on the SAME switch.
    for rel in [
        "condukt/skills/condukt/SKILL.md",
        "fde/skills/loop/SKILL.md",
        "scout/skills/scout/SKILL.md",
    ] {
        let md = read(rel);
        assert!(
            md.contains("condukt state autonomy-check"),
            "{rel} must reference the `condukt state autonomy-check` switch"
        );
    }

    // (ii) The loop (stage-3 piece 14 moved it from /flow to /fde:loop; the flow SKILL
    // is a shim now) states the stop ruling: the stop is decided by `fde stop-gate`
    // and the circuit trip, never by the LLM; worker blocked and pivot never stop
    // (re-inject once; unresolved -> `backlog fail` with a reason and move on).
    let flow = read("fde/skills/loop/SKILL.md");
    assert!(
        flow.contains("停止は LLM の判断ではなく、Stop hook の `fde stop-gate` が決める")
            && flow.contains("condukt の circuit の trip"),
        "fde loop SKILL must state stop-gate / circuit trip decide the stop, not the LLM"
    );
    assert!(
        flow.contains(
            "worker の blocked は停止理由ではない。spec-gap の divert、pivot 兆候、merge conflict、測れない決定（未測定）も、どれもループを止めない。"
        ),
        "fde loop SKILL must state worker blocked / pivot never stop the loop"
    );
    assert!(
        flow.contains("人間の判断待ちは停止理由ではない。自律モードでは Step 0.5 の `--resolve`"),
        "fde loop SKILL must state human-wait is not a stop reason under autonomy"
    );
    assert!(
        flow.contains("`backlog fail` に残し、ループは次へ進む") && flow.contains("再投入"),
        "fde loop SKILL worker-blocked rule must re-inject, then `backlog fail` with a reason and move on"
    );
    // The deploy/push GATED approval MOVED from a residual stop to a pre-granted
    // permission (2026-08-07). flow must still name it — silently dropping the
    // gate from the docs is exactly how a reader would lose track of where the
    // enforcement went — and must say explicitly that `--approval` is what
    // carries it, so the prose cannot drift back into claiming a prompt that no
    // longer fires.
    assert!(
        flow.contains("GATED な push の承認"),
        "fde loop SKILL must still name the GATED push approval"
    );
    assert!(
        flow.contains("--approval"),
        "fde loop SKILL must document the `--approval` permission framing that \
         replaced the deploy/push GATED prompt"
    );
    // The one thing the standing grant does NOT cover must be stated where a
    // reader of the skill will see it.
    assert!(
        flow.contains("block") && flow.contains("破壊は絶対に緩まない"),
        "fde loop SKILL must state that `--approval` does not relax `block`"
    );

    // (iii) condukt keeps the worker-blocked escalation AND the GATED carve-out.
    let condukt = read("condukt/skills/condukt/SKILL.md");
    assert!(
        condukt
            .lines()
            .any(|l| l.contains("blocked") && l.contains("AskUserQuestion")),
        "condukt SKILL must keep the worker-`blocked` -> AskUserQuestion escalation"
    );
    assert!(
        condukt.contains("gated") && condukt.contains("deploy"),
        "condukt SKILL must keep the deploy/gated approval carve-out"
    );
    // Phase 3 consent is now resolved by `condukt policy agree` (user ruling
    // 2026-12-12 A5), which replaced the `policy answer --approval` route; the
    // SKILL must keep documenting `--approval` (it still frames the other
    // permission-approval gates and states why Phase 3 no longer uses it), so a
    // vanished string means the prose drifted away from that contract.
    assert!(
        condukt.contains("--approval"),
        "condukt SKILL must route the Phase 3 consent gate through `--approval`"
    );
    // The --dry-run stop is invariant regardless of autonomy.
    assert!(
        condukt.contains("--dry-run"),
        "condukt SKILL must keep the --dry-run stop (invariant under autonomy)"
    );
}

/// Assert this consultation is journaled **without** being recorded as a
/// self-answer: exactly one row, carrying `expected_policy`, naming no chosen
/// option.
///
/// This replaces an older `assert!(!gate-decisions.jsonl.exists())`. That check
/// and this one protect the same named invariant — the message on the old
/// assertion was "must not be journaled *as a self-answer*" — but file-absence
/// was a proxy that happened to hold only because escalate/block were not
/// recorded at all. Now that every consultation is journaled, the proxy would
/// fail while the invariant holds, so it is asserted directly. This form is
/// strictly stronger on the invariant's own axis: absence proved nothing about
/// what a row would have said, whereas this rejects a row claiming `auto` or
/// naming a choice.
fn assert_journaled_but_not_self_answered(dir: &std::path::Path, expected_policy: &str) {
    let path = dir.join("gate-decisions.jsonl");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "the consultation must be journaled at {}: {e} — an unrecorded escalate is \
             indistinguishable from a gate that never fired",
            path.display()
        )
    });
    let rows: Vec<serde_json::Value> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str(l)
                .unwrap_or_else(|e| panic!("journal line is not JSON: {e} — {l:?}"))
        })
        .collect();
    assert_eq!(rows.len(), 1, "exactly one consultation expected: {rows:?}");
    let row = &rows[0];
    assert_eq!(
        row["policy"],
        serde_json::json!(expected_policy),
        "wrong verdict recorded: {row}"
    );
    assert_eq!(
        row["chosen"],
        serde_json::json!(""),
        "nothing was self-answered, so no option may be recorded as chosen: {row}"
    );
}
