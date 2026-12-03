#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-u1-direct-ask, 2026-12-04): the "U" (unclassified) sites of
//! docs/specs/blastguard-family-catalog.md that hand-write an Ask inside an
//! already-migrated family must be decided by declarative rules, not by
//! `Decision` builders in `.rs` files.
//!
//! Site table (measured at main d85ac19c0):
//!
//! | site | family / rules file | state today |
//! |---|---|---|
//! | `detect/find_xargs/parallel.rs` `fn ask` (called 17x in `reduce`) + the `--plus` cut `Decision::ask(` in `parallel_decision` | FindXargs / `rules/find_xargs.toml` (`tool = "parallel"`) | hand-written; the Ask text reaches the engine only as the relayed payload reason (`xargs-payload-ask`, `{exec.reason}`) |
//! | `detect/echo_script_file.rs` `judge_content`, the `Reader::Shell` arm `Decision::ask(format!("{shape}: {r}"))` | ScriptFile / `rules/script_file.toml` (`tool = "echo"`) | hand-written prefix on a relayed Ask; engine sees `script-file-echo-payload-ask` |
//! | `detect/readonly.rs` `unknown_verb_protected_ask(_after)` | Readonly / `rules/readonly.toml` | ALREADY MIGRATED (both only call `gather` + `judge_readonly`); the catalog line is stale. Guarded GREEN here, nothing RED. |
//!
//! The catalog says "`ask()` (9 箇所)"; the measured count is 17 call sites of
//! `fn ask` in `reduce` plus 1 direct `Decision::ask(` (`--plus`) = 18 Ask
//! reasons, of which 1 (the "cannot split" one, rule `parallel-unsplittable-ask`)
//! and 2 more (`parallel-perl-option-value-ask`,
//! `parallel-remove-file-listed-ask`) have no command I could make reach them
//! at the detect level (probe, see report), so they are pinned in the toml only
//! and have no behaviour row. The two numbers (9 vs 18) are NOT reconciled.
//!
//! Contract pinned (the implementer's design for everything else is free):
//! - rule ids below, in `rules/find_xargs.toml` (`tool = "parallel"`) and
//!   `rules/script_file.toml` (`tool = "echo"`), `decision = "ask"`;
//! - the reason text is byte-identical to today's and lives in the toml
//!   (placeholder-free for parallel; `{script.shape}: {script.detail}` for the
//!   echo rule, where `{script.shape}` = the "`echo` writes `x`, and another
//!   part of this command may run that file ..." sentence the site builds
//!   today, now a fact);
//! - `parallel.rs` and `echo_script_file.rs` contain no `Decision` builder and
//!   none of the legacy Ask text;
//! - the engine attributes the rows' verdicts to those ids
//!   (`shadow::compose_detect(cmd, Decision::Allow, None)`, the same probe
//!   `parallel_feed_rules_migrated_red_20261204.rs` uses).
//!
//! NOT CLAIMED: that every other `Decision` builder in the FindXargs /
//! ScriptFile families (e.g. `placed_paths_feed`'s system-harm Deny, other
//! files under `detect/find_xargs/`) is migrated; those are other rows.
//! The three unreachable-by-probe reasons above have no behaviour test.

use blastguard::detect::detect_scoped;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

const HARM_MARK: &str = "[system harm: refused on every request, never handed back as a question]";

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// The lines of the `[[rule]]` block whose `id = "<id>"`, if any.
fn block_of(toml: &str, id: &str) -> Option<Vec<String>> {
    let lines: Vec<&str> = toml.lines().collect();
    let want = format!("\"{id}\"");
    let at = lines.iter().position(|l| {
        let t = l.trim();
        t.starts_with("id")
            && t.trim_start_matches("id").trim_start().starts_with('=')
            && t.split('=').nth(1).map(str::trim) == Some(want.as_str())
    })?;
    let mut out = Vec::new();
    for l in &lines[at..] {
        if !out.is_empty() && l.trim().starts_with("[[") {
            break;
        }
        out.push((*l).to_string());
    }
    Some(out)
}

/// `key = "value"` inside the block of `id` (single-line string values only).
fn field_of(toml: &str, id: &str, key: &str) -> Option<String> {
    let blk = block_of(toml, id)?;
    for l in blk {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                let v = v.trim();
                let v = v.strip_prefix('"')?.strip_suffix('"')?;
                return Some(v.replace("\\\"", "\"").replace("\\\\", "\\"));
            }
        }
    }
    None
}

/// Source text with `//` comment lines and `//` tails removed (a tail inside a
/// string literal is left alone when it follows an odd quote count).
fn code_only(rel: &str) -> String {
    let src = read_src(rel);
    let mut out = String::new();
    for l in src.lines() {
        let t = l.trim_start();
        if t.starts_with("//") {
            continue;
        }
        let mut cut = l.len();
        if let Some(i) = l.find("//") {
            if l[..i].matches('"').count() % 2 == 0 {
                cut = i;
            }
        }
        out.push_str(&l[..cut]);
        out.push('\n');
    }
    out
}

/// The text of `fn <name>(` up to the first following line that is exactly `}`.
fn fn_body(code: &str, sig: &str) -> String {
    let at = code
        .find(sig)
        .unwrap_or_else(|| panic!("`{sig}` not found (non-vacuity)"));
    let rest = &code[at..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    rest[..end].to_string()
}

const BUILDERS: &[&str] = &[
    "Decision::ask(",
    "Decision::deny(",
    "Decision::deny_system_harm(",
    "Decision::Ask(format",
    "Decision::Deny(format",
    "recommend_against(",
];

struct PRule {
    id: &'static str,
    /// The byte-identical reason text of today's Ask.
    reason: &'static str,
    /// A single-source-line fragment of the legacy literal (must vanish from
    /// `parallel.rs`).
    legacy: &'static str,
    /// A command that reaches it at detect level (None = no reaching command found).
    row: Option<&'static str>,
}

const PARALLEL_RULES: &[PRule] = &[
    PRule {
        id: "parallel-unsplittable-ask",
        reason: "blastguard cannot split the `parallel` command line into words, so it cannot read what it runs",
        legacy: "blastguard cannot split the `parallel` command line into words",
        row: None,
    },
    PRule {
        id: "parallel-unmodelled-option-ask",
        reason: "`parallel` has an option blastguard does not model (or one it cannot read), so it cannot tell which command lines the items are substituted into",
        legacy: "`parallel` has an option blastguard does not model",
        row: Some("parallel --bogus-option echo {} ::: a b"),
    },
    PRule {
        id: "parallel-perl-replacement-ask",
        reason: "`parallel` has a perl replacement expression `{= … =}`, which blastguard cannot read",
        legacy: "`parallel` has a perl replacement expression",
        row: Some("parallel echo {= s/a/b/ =} ::: a b"),
    },
    PRule {
        id: "parallel-retry-failed-ask",
        reason: "`parallel --retry-failed` runs the command lines read back from its `--joblog` file, which blastguard cannot read",
        legacy: "`parallel --retry-failed` runs the command lines",
        row: Some("parallel --retry-failed"),
    },
    PRule {
        id: "parallel-header-unreadable-ask",
        reason: "`parallel --header` names the columns from data blastguard cannot read, so it cannot tell which command lines the items are substituted into",
        legacy: "`parallel --header` names the columns",
        row: Some("parallel --header : echo {a} :::: f.txt"),
    },
    PRule {
        id: "parallel-csv-quoted-ask",
        reason: "`parallel --csv` reads quoted CSV records, which blastguard cannot split the way parallel does",
        legacy: "`parallel --csv` reads quoted CSV records",
        row: Some("parallel --csv echo {1} ::: 'a\"b'"),
    },
    PRule {
        id: "parallel-uncombinable-sources-ask",
        reason: "`parallel` has input sources or grouping blastguard cannot combine into command lines (files mixed with items, too many tuples, grouping over several sources or columns)",
        legacy: "`parallel` has input sources or grouping blastguard cannot combine",
        row: Some("parallel echo {} :::: f.txt ::: a b"),
    },
    PRule {
        id: "parallel-colsep-regex-ask",
        reason: "`parallel --colsep` is a regular expression blastguard cannot evaluate the way parallel does, so it cannot tell which columns the items split into",
        legacy: "`parallel --colsep` is a regular expression",
        row: Some("parallel --colsep '(a)' echo {1} ::: x"),
    },
    PRule {
        id: "parallel-perl-option-value-ask",
        reason: "a `parallel` option value is a perl expression parallel evaluates, which blastguard cannot read",
        legacy: "a `parallel` option value is a perl expression",
        row: None,
    },
    PRule {
        id: "parallel-limit-shell-ask",
        reason: "`parallel --limit` runs a shell command before each job, which blastguard does not treat as harmless",
        legacy: "`parallel --limit` runs a shell command",
        row: Some("parallel --limit 'true' echo {} ::: a"),
    },
    PRule {
        id: "parallel-compress-program-ask",
        reason: "`parallel` runs the program of `--compress-program` / `--decompress-program` on every job's output, and it is not a known compressor",
        legacy: "`parallel` runs the program of `--compress-program`",
        row: Some("parallel --compress --compress-program mycomp echo {} ::: a"),
    },
    PRule {
        id: "parallel-home-output-ask",
        reason: "`parallel` writes a job log, results or returned file into the home directory outside the working tree, so blastguard cannot treat it as harmless",
        legacy: "`parallel` writes a job log, results or returned file",
        row: Some("parallel --joblog ~/x.log echo {} ::: a"),
    },
    PRule {
        id: "parallel-wd-system-dir-ask",
        reason: "`parallel --wd` runs every job inside a system directory, so blastguard cannot treat what it runs there as harmless",
        legacy: "`parallel --wd` runs every job inside a system directory",
        row: Some("parallel --wd /etc echo {} ::: a"),
    },
    PRule {
        id: "parallel-no-command-unknown-input-ask",
        reason: "`parallel` without a command runs its input items as commands, and those come from a file, a redirect or an expansion, so blastguard cannot read them",
        legacy: "`parallel` without a command runs its input items as commands",
        row: Some("parallel < f.txt"),
    },
    PRule {
        id: "parallel-program-from-input-ask",
        reason: "`parallel` takes the program to run from its input items, so blastguard cannot treat the command lines it built as the whole story",
        legacy: "`parallel` takes the program to run from its input items",
        row: Some("parallel {} ::: a b"),
    },
    PRule {
        id: "parallel-input-as-code-ask",
        reason: "`parallel` hands input items from a file, a redirect, an expansion or `--pipe` to a shell, an interpreter or the command position, so they are executed as code blastguard cannot read",
        legacy: "`parallel` hands input items from a file, a redirect",
        row: Some("parallel -j1 --pipe sh"),
    },
    PRule {
        id: "parallel-remove-file-listed-ask",
        reason: "`parallel` removes the paths listed in a file that is not on the command line, so blastguard cannot read what it deletes",
        legacy: "`parallel` removes the paths listed in a file",
        row: None,
    },
    PRule {
        id: "parallel-plus-cut-ask",
        reason: "`parallel --plus` replacement string is cut by a shell separator, so what it substitutes and runs cannot be read",
        legacy: "`parallel --plus` replacement string is cut by a shell separator",
        row: Some("parallel --plus echo {a;b ::: x"),
    },
];

const ECHO_ID: &str = "script-file-echo-shell-payload-ask";
const ECHO_REASON: &str = "{script.shape}: {script.detail}";
const ECHO_ROW: &str = "echo 'eval $x' >> s.sh && sh s.sh";
const ECHO_SHAPE: &str = "`echo` writes `s.sh`, and another part of this command may run that file, so the written text is judged as the shell script it is";

fn text_of(d: &Decision) -> String {
    match d {
        Decision::Allow => "<allow>".to_string(),
        Decision::Ask(r) | Decision::Deny(r) => r.clone(),
    }
}

fn find_xargs_toml() -> String {
    fs::read_to_string(crate_path("rules/find_xargs.toml")).expect("rules/find_xargs.toml")
}

fn script_file_toml() -> String {
    fs::read_to_string(crate_path("rules/script_file.toml")).expect("rules/script_file.toml")
}

/// Every parallel Ask is a rule in `rules/find_xargs.toml`: fixed id, `ask`,
/// `tool = "parallel"`, reason text byte-identical and owned by the toml.
#[test]
fn parallel_ask_rules_defined_with_reason_text() {
    let toml = find_xargs_toml();
    let mut bad = Vec::new();
    for r in PARALLEL_RULES {
        let Some(blk) = block_of(&toml, r.id) else {
            bad.push(format!("{}: not defined in rules/find_xargs.toml", r.id));
            continue;
        };
        if field_of(&toml, r.id, "decision").as_deref() != Some("ask") {
            bad.push(format!(
                "{}: decision {:?}, want \"ask\"",
                r.id,
                field_of(&toml, r.id, "decision")
            ));
        }
        if !blk.iter().any(|l| l.trim() == "tool = \"parallel\"") {
            bad.push(format!("{}: no `tool = \"parallel\"` match", r.id));
        }
        if field_of(&toml, r.id, "reason").as_deref() != Some(r.reason) {
            bad.push(format!(
                "{}: reason {:?}, want {:?}",
                r.id,
                field_of(&toml, r.id, "reason"),
                r.reason
            ));
        }
    }
    assert!(bad.is_empty(), "parallel Ask rules missing/wrong: {bad:#?}");
}

/// The echo shell-payload Ask is a rule in `rules/script_file.toml`.
#[test]
fn echo_shell_payload_ask_rule_defined() {
    let toml = script_file_toml();
    let Some(blk) = block_of(&toml, ECHO_ID) else {
        panic!("{ECHO_ID}: not defined in rules/script_file.toml");
    };
    assert_eq!(
        field_of(&toml, ECHO_ID, "decision").as_deref(),
        Some("ask"),
        "{ECHO_ID}: decision"
    );
    assert!(
        blk.iter().any(|l| l.trim() == "tool = \"echo\""),
        "{ECHO_ID}: no `tool = \"echo\"` match"
    );
    assert_eq!(
        field_of(&toml, ECHO_ID, "reason").as_deref(),
        Some(ECHO_REASON),
        "{ECHO_ID}: reason must be the shape + relayed payload reason, owned by the toml"
    );
}

/// `parallel.rs` builds no `Decision`: neither `fn ask` nor the `--plus` cut.
/// Non-vacuity: the scan sees the real functions (`reduce`, `parallel_decision`)
/// and the `detect_bash(` re-analysis calls that stay.
#[test]
fn parallel_rs_builds_no_decisions() {
    let code = code_only("src/detect/find_xargs/parallel.rs");
    for must in ["fn reduce(", "fn parallel_decision(", "detect_bash("] {
        assert!(
            code.contains(must),
            "non-vacuity: parallel.rs scan does not see `{must}`"
        );
    }
    let reduce = fn_body(&code, "fn reduce(");
    assert!(
        reduce.len() > 2000 && reduce.contains("acc.record("),
        "non-vacuity: `reduce` body scan too small ({} bytes)",
        reduce.len()
    );
    let found: Vec<&str> = BUILDERS
        .iter()
        .copied()
        .filter(|b| code.contains(*b))
        .collect();
    assert!(
        found.is_empty(),
        "parallel.rs still builds Decisions by hand: {found:?}"
    );
    assert!(
        !code.contains("fn ask(acc: VerdictAcc") && !code.contains("fn ask(mut acc: VerdictAcc"),
        "parallel.rs still defines the hand-written `fn ask(acc, why)` helper"
    );
}

/// The legacy Ask sentences are gone from `parallel.rs` (they live in the toml).
#[test]
fn parallel_legacy_reason_text_removed() {
    let code = code_only("src/detect/find_xargs/parallel.rs");
    assert!(code.contains("fn reduce("), "non-vacuity: scan sees reduce");
    let left: Vec<&str> = PARALLEL_RULES
        .iter()
        .map(|r| r.legacy)
        .filter(|f| code.contains(*f))
        .collect();
    assert!(
        left.is_empty(),
        "legacy parallel Ask text remains: {left:#?}"
    );
}

/// `echo_script_file.rs` builds no `Decision` (the `Reader::Shell` prefix Ask).
/// Non-vacuity: the scan sees the shell arm and the `decide(TOOL_ECHO` calls.
#[test]
fn echo_script_file_builds_no_decisions() {
    let code = code_only("src/detect/echo_script_file.rs");
    for must in [
        "fn judge_content(",
        "analyze_shell_payload(",
        "decide(TOOL_ECHO",
    ] {
        assert!(
            code.contains(must),
            "non-vacuity: echo_script_file.rs scan does not see `{must}`"
        );
    }
    let body = fn_body(&code, "fn judge_content(");
    assert!(
        body.len() > 800,
        "non-vacuity: `judge_content` body scan too small ({} bytes)",
        body.len()
    );
    let found: Vec<&str> = BUILDERS
        .iter()
        .copied()
        .filter(|b| code.contains(*b))
        .collect();
    assert!(
        found.is_empty(),
        "echo_script_file.rs still builds Decisions by hand: {found:?}"
    );
}

/// Attribution: with a legacy Allow the engine alone decides, and it names the
/// pinned rule and carries the byte-identical reason. Today these rows are
/// attributed to the generic relay rules (`xargs-payload-ask` /
/// `script-file-echo-payload-ask`).
#[test]
fn engine_attributes_rows_to_the_pinned_rule_ids() {
    let mut bad = Vec::new();
    let mut rows = 0;
    for r in PARALLEL_RULES {
        let Some(cmd) = r.row else { continue };
        rows += 1;
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        let id = diff.and_then(|d| d.rule_id);
        if id.as_deref() != Some(r.id) {
            bad.push(format!("{cmd:?}: rule id {id:?}, want {:?}", r.id));
        }
        if !matches!(fin, Decision::Ask(_)) || text_of(&fin) != r.reason {
            bad.push(format!("{cmd:?}: final {fin:?}, want Ask({:?})", r.reason));
        }
    }
    assert!(rows >= 13, "non-vacuity: only {rows} parallel rows");
    let (fin, diff) = compose_detect(ECHO_ROW, Decision::Allow, None);
    let id = diff.and_then(|d| d.rule_id);
    if id.as_deref() != Some(ECHO_ID) {
        bad.push(format!("{ECHO_ROW:?}: rule id {id:?}, want {ECHO_ID:?}"));
    }
    if !matches!(fin, Decision::Ask(_)) || !text_of(&fin).starts_with(&format!("{ECHO_SHAPE}: ")) {
        bad.push(format!("{ECHO_ROW:?}: final {fin:?}"));
    }
    assert!(
        bad.is_empty(),
        "engine does not own these verdicts: {bad:#?}"
    );
}

// ---------------------------------------------------------------------------
// GREEN today, must stay GREEN: detect-level parity and guards.
// ---------------------------------------------------------------------------

fn scoped(cmd: &str) -> Decision {
    detect_scoped("Bash", Some(&json!({ "command": cmd })), &SafeRoots::none())
}

/// Every parallel row is an Ask with exactly today's reason text.
#[test]
fn parallel_rows_keep_verdict_and_reason() {
    let mut bad = Vec::new();
    let mut rows = 0;
    for r in PARALLEL_RULES {
        let Some(cmd) = r.row else { continue };
        rows += 1;
        let d = scoped(cmd);
        if !matches!(d, Decision::Ask(_)) || text_of(&d) != r.reason {
            bad.push(format!("{cmd:?}: got {d:?}"));
        }
    }
    assert!(rows >= 13, "non-vacuity: only {rows} parallel rows");
    assert!(bad.is_empty(), "parallel verdict/reason changed: {bad:#?}");
}

/// The echo row is an Ask whose reason is the shape sentence, `: `, then the
/// payload's own reason.
#[test]
fn echo_row_keeps_verdict_and_reason() {
    let d = scoped(ECHO_ROW);
    let t = text_of(&d);
    assert!(matches!(d, Decision::Ask(_)), "got {d:?}");
    assert!(
        t.starts_with(&format!(
            "{ECHO_SHAPE}: the command word `$x` is an expansion"
        )),
        "reason changed: {t:?}"
    );
}

/// System-harm Denies keep `SYSTEM_HARM_MARK`: an echoed script that removes a
/// system directory is still a marked Deny (not turned into the new Ask), and
/// the existing xargs feed rule keeps its mark. The new Ask rules carry none.
#[test]
fn system_harm_denies_keep_the_mark() {
    let d = scoped("echo 'rm -rf /' >> /tmp/s.sh && sh /tmp/s.sh");
    assert!(
        matches!(&d, Decision::Deny(r) if r.contains(HARM_MARK)),
        "echoed system-harm payload must stay a marked Deny: {d:?}"
    );
    let toml = find_xargs_toml();
    let feed = field_of(&toml, "xargs-feed-system", "decision");
    assert_eq!(feed.as_deref(), Some("deny"), "xargs-feed-system decision");
    let harm = field_of(&toml, "find-delete-system-harm", "reason").unwrap_or_default();
    assert!(
        harm.ends_with(HARM_MARK),
        "find-delete-system-harm lost its mark"
    );
    for r in PARALLEL_RULES {
        let reason = field_of(&toml, r.id, "reason").unwrap_or_default();
        let decision = field_of(&toml, r.id, "decision").unwrap_or_default();
        // Vacuity guard: only meaningful once the rule exists, so a missing rule
        // is reported by `parallel_ask_rules_defined_with_reason_text`.
        if !reason.is_empty() {
            assert!(
                decision == "ask" && !reason.contains(HARM_MARK),
                "{}: an Ask rule must not be a (marked) Deny: {decision} / {reason}",
                r.id
            );
        }
    }
}

/// `readonly.rs` U-site is already migrated: both entry points only gather
/// facts and call the engine, and the rules that own the text exist.
#[test]
fn readonly_unknown_verb_site_is_already_rule_decided() {
    let code = code_only("src/detect/readonly.rs");
    for sig in [
        "fn unknown_verb_protected_ask(",
        "fn unknown_verb_protected_ask_after(",
    ] {
        let body = fn_body(&code, sig);
        assert!(
            body.contains("judge_readonly(") || body.contains("unknown_verb_protected_ask_after("),
            "non-vacuity: `{sig}` no longer reaches the engine: {body}"
        );
        let found: Vec<&str> = BUILDERS
            .iter()
            .copied()
            .filter(|b| body.contains(*b))
            .collect();
        assert!(found.is_empty(), "`{sig}` builds Decisions: {found:?}");
    }
    let toml = fs::read_to_string(crate_path("rules/readonly.toml")).expect("rules/readonly.toml");
    for id in [
        "readonly-unknown-verb-protected-operand",
        "readonly-exec-flag-protected-operand",
        "readonly-pager-env-protected-operand",
    ] {
        assert_eq!(
            field_of(&toml, id, "decision").as_deref(),
            Some("ask"),
            "{id} missing from rules/readonly.toml"
        );
    }
    let d = scoped("frobnicate .claude/settings.json");
    assert!(
        matches!(&d, Decision::Ask(r) if r.contains("is a command blastguard has no rule for")),
        "unknown verb on a protected operand must stay an Ask: {d:?}"
    );
}
