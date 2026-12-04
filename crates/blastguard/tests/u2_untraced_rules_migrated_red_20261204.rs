#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED + pinning (mig-u2-trace, 2026-12-04): the catalog's "未分類（U）" sites that
//! were marked "辿れていない" (docs/specs/blastguard-family-catalog.md), traced at
//! main d85ac19c0.
//!
//! TRACE RESULT
//!
//! 1. `src/deletion.rs:549,619` `OperandJudgement::Refused(.. SYSTEM_HARM_MARK ..)`
//!    -> (a) ALREADY RULE-DRIVEN. `deletion.rs` builds no `Decision`: `judge_rm`
//!    returns `RmJudgement::Deny(String)` (`deletion.rs` `refused_reason`), the rm
//!    arm wraps it as `mk(class::DELETION_DENY, reason)` / `mk(class::
//!    SYSTEM_DIR_REFUSAL, reason)` (`detect/rm.rs`), and `detect/rm/decide.rs`
//!    `eval_rm_facts` evaluates it with `rules/rm.toml` (`rm-deletion-deny`,
//!    `rm-system-dir-refusal`, reason `{rm.detail}`). Pinned GREEN below.
//! 2. `detect/payload.rs` `reanalysis_text` (only caller `detect.rs`
//!    `unknown_wrapper_ask`) -> (b) HAND-WRITTEN: `Decision::ask("{what} could not
//!    be read with its line breaks intact — blastguard cannot tell what command
//!    line it is, so it refuses to guess")`, `what` = "the command line behind
//!    `<head>`". Not a stdin-program (C6) decision; the owning family is
//!    C12 AnalysisLimit (it is the sibling of `analysis-limit-unknown-head-*`).
//!    RED below.
//! 3. `heredoc.rs` builds no `Decision` at all (it returns text / parts);
//!    `interpreter/python_file.rs` decides only through `judge(&facts)` (C5
//!    interpreter rules: `interpreter-python-untokenisable`,
//!    `interpreter-python-file-relayed`) -> (a), pinned GREEN. The remaining
//!    hand-written verdict of that division of labour is in `heredoc_data.rs`
//!    `judged_with_python_body_replaced`: `Decision::ask("the lines after a Python
//!    program fed on stdin could not be judged apart from its text (no stand-in
//!    line stays clear of the here-document delimiter)")` -> (b). Owning family:
//!    C5 interpreter (a Python program fed on stdin). RED below.
//!
//! NOT CLAIMED / UNVERIFIED: no detect-level command was found that reaches the
//! two (b) Asks (17 probes through `detect`; `reanalysis_text` is only reached
//! when `faithful_tail` fails, which needs tokens that are not slices of the
//! segment; the stand-in Ask needs all four `BODY_STAND_INS` to fail). The
//! behaviour rows therefore pin NEIGHBOURING verdict classes and cannot prove the
//! rule fires; reachability of the two Asks is UNDETERMINED, not "unreachable".
//! The rule fragments pin reason text byte for byte; the fact names / placeholder
//! other than `{analysis.head}` are the implementer's design.

use blastguard::detect::detect_scoped;
use blastguard::model::{Decision, SYSTEM_HARM_MARK};
use blastguard::scope::SafeRoots;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// The text before the first `#[cfg(test)]` (production part), comment lines
/// and trailing `//` comments (outside a string) removed.
fn code_only(src: &str) -> String {
    let prod = src.split("#[cfg(test)]").next().unwrap_or(src);
    let mut out = String::new();
    for l in prod.lines() {
        if l.trim_start().starts_with("//") {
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

/// The source of the item starting at `start_marker` up to the first line that
/// is exactly `}` (a top-level fn end). Panics if the anchor is missing, so a
/// renamed function cannot make a scan pass vacuously.
fn fn_text(src: &str, start_marker: &str) -> String {
    let at = src
        .find(start_marker)
        .unwrap_or_else(|| panic!("anchor {start_marker:?} not found: scan would be vacuous"));
    let rest = &src[at..];
    let end = rest.find("\n}\n").map_or(rest.len(), |i| i + 3);
    rest[..end].to_string()
}

/// The `[[rule]]` table with `id` from `rules/<file>`, parsed as TOML.
fn rule_of(file: &str, id: &str) -> Option<toml::Value> {
    let text = read_src(&format!("rules/{file}"));
    let doc: toml::Value = toml::from_str(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
    let rules = doc.get("rule")?.as_array()?;
    assert!(
        rules.len() >= 5,
        "{file}: only {} rules parsed",
        rules.len()
    );
    rules
        .iter()
        .find(|r| r.get("id").and_then(|v| v.as_str()) == Some(id))
        .cloned()
}

struct NewRule {
    file: &'static str,
    id: &'static str,
    tool: &'static str,
    decision: &'static str,
    fragments: &'static [&'static str],
    placeholders: &'static [&'static str],
}

const NEW_RULES: &[NewRule] = &[
    // detect/payload.rs `reanalysis_text`, family C12 AnalysisLimit.
    NewRule {
        file: "analysis_limit.toml",
        id: "analysis-limit-unknown-wrapper-tail-line-breaks-lost",
        tool: "analysis_limit",
        decision: "ask",
        fragments: &[
            "the command line behind `",
            "` could not be read with its line breaks intact — blastguard cannot tell what \
command line it is, so it refuses to guess",
        ],
        placeholders: &["{analysis.head}"],
    },
    // detect/heredoc_data.rs `judged_with_python_body_replaced`, family C5.
    NewRule {
        file: "interpreter.toml",
        id: "interpreter-python-stdin-body-no-stand-in",
        tool: "interpreter",
        decision: "ask",
        fragments: &[
            "the lines after a Python program fed on stdin could not be judged apart from its \
text (no stand-in line stays clear of the here-document delimiter)",
        ],
        placeholders: &[],
    },
];

/// RED today: neither rule exists.
#[test]
fn u2_new_rules_defined_with_decision_and_reason() {
    let mut bad = Vec::new();
    for r in NEW_RULES {
        let Some(rule) = rule_of(r.file, r.id) else {
            bad.push(format!("{}: not defined in rules/{}", r.id, r.file));
            continue;
        };
        if rule.get("decision").and_then(|v| v.as_str()) != Some(r.decision) {
            bad.push(format!("{}: decision is not {:?}", r.id, r.decision));
        }
        let tool = rule
            .get("match")
            .and_then(|m| m.get("tool"))
            .and_then(|t| t.as_str());
        if tool != Some(r.tool) {
            bad.push(format!(
                "{}: match.tool is {tool:?}, want {:?}",
                r.id, r.tool
            ));
        }
        let reason = rule.get("reason").and_then(|v| v.as_str()).unwrap_or("");
        let mut from = 0;
        for frag in r.fragments {
            match reason[from..].find(frag) {
                Some(i) => from += i + frag.len(),
                None => {
                    bad.push(format!("{}: reason lacks fragment {frag:?} in order", r.id));
                    break;
                }
            }
        }
        for p in r.placeholders {
            if !reason.contains(p) {
                bad.push(format!("{}: reason lacks placeholder {p}", r.id));
            }
        }
    }
    assert!(bad.is_empty(), "U2 rules wrong: {bad:#?}");
}

/// RED today: `reanalysis_text` builds the Ask itself.
#[test]
fn u2_reanalysis_text_builds_no_decision() {
    let src = read_src("src/detect/payload.rs");
    let body = code_only(&fn_text(&src, "pub(super) fn reanalysis_text("));
    // Non-vacuity: the anchored body is the real function.
    assert!(
        body.contains("word_separators_lost") && body.contains("tail_text"),
        "anchored reanalysis_text body is not the expected function: {body}"
    );
    let mut bad = Vec::new();
    for needle in [
        "Decision::ask(",
        "Decision::Ask(",
        "Decision::deny(",
        "Decision::Deny(",
        "line breaks intact",
        "refuses to guess",
    ] {
        if body.contains(needle) {
            bad.push(needle);
        }
    }
    assert!(
        bad.is_empty(),
        "payload.rs reanalysis_text still hand-builds its verdict: {bad:?}"
    );
}

/// RED today: `judged_with_python_body_replaced` builds the Ask itself.
#[test]
fn u2_python_body_stand_in_failure_builds_no_decision() {
    let src = read_src("src/detect/heredoc_data.rs");
    let body = code_only(&fn_text(
        &src,
        "pub(super) fn judged_with_python_body_replaced(",
    ));
    assert!(
        body.contains("python_body_replaced_by_pass")
            && body.contains("detect_bash_after_data_bodies"),
        "anchored judged_with_python_body_replaced body is not the expected function: {body}"
    );
    let mut bad = Vec::new();
    for needle in [
        "Decision::ask(",
        "Decision::Ask(",
        "Decision::deny(",
        "Decision::Deny(",
        "could not be judged apart",
        "stays clear of the here-document",
    ] {
        if body.contains(needle) {
            bad.push(needle);
        }
    }
    assert!(
        bad.is_empty(),
        "heredoc_data.rs still hand-builds the python-body stand-in verdict: {bad:?}"
    );
    // The whole production part of the file must not carry the text either.
    let whole = code_only(&src);
    assert!(
        !whole.contains("could not be judged apart"),
        "heredoc_data.rs production code still carries the stand-in reason text"
    );
}

// ---------------------------------------------------------------------------
// (a) sites: pinning that the path is rule-driven (GREEN today, must stay GREEN).
// ---------------------------------------------------------------------------

/// Site 1: `deletion.rs` builds no `Decision`; the Refused reason (with
/// SYSTEM_HARM_MARK) is handed to the engine as `{rm.detail}`.
#[test]
fn u2_deletion_refused_reaches_engine_as_rm_facts() {
    let del = code_only(&read_src("src/deletion.rs"));
    // Non-vacuity: the Refused + mark producers are in the scanned text.
    assert!(
        del.contains("OperandJudgement::Refused(") && del.contains("SYSTEM_HARM_MARK"),
        "deletion.rs no longer holds the Refused + SYSTEM_HARM_MARK producers"
    );
    for needle in ["Decision::", "deny_system_harm"] {
        assert!(
            !del.contains(needle),
            "deletion.rs builds a Decision itself ({needle})"
        );
    }

    let rm = code_only(&read_src("src/detect/rm.rs"));
    assert!(
        rm.contains("RmJudgement::Deny(reason) => return mk(class::DELETION_DENY, reason)"),
        "rm.rs no longer wraps judge_rm's Deny as class DELETION_DENY"
    );
    assert!(
        rm.contains("return mk(class::SYSTEM_DIR_REFUSAL, reason)"),
        "rm.rs no longer wraps system_dir_refusal as class SYSTEM_DIR_REFUSAL"
    );

    let decide = code_only(&read_src("src/detect/rm/decide.rs"));
    assert!(
        decide.contains("rules.evaluate_rm(facts)"),
        "rm/decide.rs does not evaluate the rm facts with the rule engine"
    );

    for (id, class) in [
        ("rm-deletion-deny", "deletion_deny"),
        ("rm-system-dir-refusal", "system_dir_refusal"),
    ] {
        let r = rule_of("rm.toml", id).unwrap_or_else(|| panic!("rules/rm.toml lacks {id}"));
        assert_eq!(
            r.get("decision").and_then(|v| v.as_str()),
            Some("deny"),
            "{id}"
        );
        assert_eq!(
            r.get("reason").and_then(|v| v.as_str()),
            Some("{rm.detail}"),
            "{id}"
        );
        let classes: Vec<&str> = r
            .get("match")
            .and_then(|m| m.get("rm.classes"))
            .and_then(|c| c.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
            .unwrap_or_default();
        assert_eq!(classes, vec![class], "{id} match rm.classes");
    }
}

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn project_scope() -> SafeRoots {
    SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    )
}

fn deny_reason(d: &Decision) -> Option<&str> {
    match d {
        Decision::Deny(r) => Some(r),
        _ => None,
    }
}

/// Site 1 behaviour: system-harm stays Deny with the mark, through `judge_rm`
/// directly and through the detect entry.
#[test]
fn u2_deletion_system_directory_stays_deny_with_mark() {
    use blastguard::deletion::{judge_rm, RmJudgement};
    let scope = project_scope();
    match judge_rm(&scope, &["/etc/zzfoo"], Some("/home/yuki/proj")) {
        RmJudgement::Deny(r) => {
            assert!(r.contains(SYSTEM_HARM_MARK), "no mark in {r}");
            assert!(r.contains("is a system directory"), "{r}");
        }
        other => panic!("judge_rm(/etc/zzfoo) is not a Deny: {other:?}"),
    }
    for cmd in [
        "rm -rf /etc/zzfoo",
        "rm -rf /usr/local/share/zzfoo",
        "true && rm -rf /usr/local/zzfoo",
    ] {
        let d = detect_scoped("Bash", Some(&json!({ "command": cmd })), &project_scope());
        let r = deny_reason(&d).unwrap_or_else(|| panic!("{cmd}: not a Deny: {d:?}"));
        assert!(
            r.contains(SYSTEM_HARM_MARK),
            "{cmd}: Deny without mark: {r}"
        );
    }
}

/// Site 3 (a part): `heredoc.rs` builds no verdict; `python_file.rs` decides only
/// through the interpreter rules.
#[test]
fn u2_heredoc_and_python_file_division_is_rule_driven() {
    let heredoc = code_only(&read_src("src/detect/heredoc.rs"));
    assert!(
        heredoc.contains("fn python_stdin_here_document"),
        "heredoc.rs anchor missing: scan would be vacuous"
    );
    for needle in [
        "Decision::ask(",
        "Decision::Ask(",
        "Decision::deny(",
        "Decision::Deny(",
    ] {
        assert!(
            !heredoc.contains(needle),
            "heredoc.rs builds a verdict: {needle}"
        );
    }

    let py = code_only(&read_src("src/detect/interpreter/python_file.rs"));
    assert!(
        py.contains("judge(&facts)") && py.contains("class::PYTHON_UNTOKENISABLE"),
        "python_file.rs no longer decides through judge(&facts)"
    );
    for needle in ["Decision::ask(", "Decision::deny(", "deny_system_harm"] {
        assert!(
            !py.contains(needle),
            "python_file.rs hand-builds a verdict: {needle}"
        );
    }
    for id in [
        "interpreter-python-untokenisable",
        "interpreter-python-file-relayed",
    ] {
        assert!(
            rule_of("interpreter.toml", id).is_some(),
            "rules/interpreter.toml lacks {id}"
        );
    }
}

/// Neighbouring verdict classes of the two (b) sites stay as they are (GREEN
/// today). They do NOT reach the (b) Asks (see NOT CLAIMED) and prove nothing
/// about rule ids.
#[test]
fn u2_neighbouring_verdict_classes_hold() {
    let scope = project_scope();
    let cases: &[(&str, &str)] = &[
        // unknown-wrapper tail with a program whose `#` comment must not swallow the call
        ("myrunner sh -c 'echo a # x\nrm -rf /etc'", "deny"),
        (
            "myrunner python3 -c \"import os # x\nos.chmod('/etc', 0)\"",
            "deny",
        ),
        // python program on stdin with a command after the delimiter
        ("python3 - <<'pass'\nprint(1)\npass\nrm -rf /etc\n", "deny"),
        (
            "python3 - <<'pass'\nprint(1)\npass\npass # .\npass # ..\npass #\nrm -rf /etc\n",
            "deny",
        ),
    ];
    for (cmd, want) in cases {
        let d = detect_scoped("Bash", Some(&json!({ "command": *cmd })), &scope);
        let got = match &d {
            Decision::Deny(_) => "deny",
            Decision::Ask(_) => "ask",
            Decision::Allow => "allow",
        };
        assert_eq!(got, *want, "{cmd:?}: {d:?}");
    }
}
