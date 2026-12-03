#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c6-stdin-program, 2026-12-03): catalog family C6 StdinProgram (a
//! program that arrives on stdin, from an upstream stage, from a here-string /
//! here-document / fd, or from `xargs` input items) must be decided by
//! declarative rules through the rule engine (`rules/stdin_program.toml`), not
//! by the hand-written sites: `src/detect/payload.rs` (the stdin-exec scan:
//! `analyze_interpreter_stdin_exec`, `shell_here_string_verdict`),
//! `src/detect/payload/exec_fds.rs` (fd-tracking Asks),
//! `src/detect/payload/stdin_program_shape.rs` (`xargs_fed_verdict`),
//! `src/detect/payload/upstream_stage.rs` and `src/detect/payload/function_shadow.rs`.
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - `Family::StdinProgram`, listed in `ruleengine::MIGRATED_FAMILIES`, rules in
//!   `rules/stdin_program.toml`, facts `tool = "stdin_program"`.
//! - Rule ids (each an `id = "..."` line in some `rules/*.toml`):
//!   Deny: `stdin-program-xargs-program-text` (xargs input items ARE the program:
//!   `xargs -I{} sh -c '{}'`), `stdin-program-fd-program-denied` (a procsub / fd
//!   program that could not be read, escalated to Deny: the `{why}; a program fed
//!   to an interpreter from an fd is denied, not asked` site).
//!   Ask: `stdin-program-xargs-unreadable` (xargs feeds a shell/interpreter whose
//!   command is built from unreadable input, items are not the program),
//!   `stdin-program-undetermined` (ONE rule for the three sites that relay a
//!   `why` built by another reader: decompound failure, procsub undetermined,
//!   group / compound reader undetermined; reason is the placeholder alone),
//!   `stdin-program-source-option` (`. /dev/stdin` with an unmodelled `source`
//!   option), `stdin-program-shell-option` (a shell fed a program on stdin with an
//!   unmodelled option), `stdin-program-interpreter-option` (same for a code
//!   interpreter), `stdin-program-unquoted-expansion` (the upstream stage emits an
//!   unquoted expansion), `stdin-program-printf-unevaluable` (the upstream
//!   `printf` cannot be evaluated statically), `stdin-program-non-literal-emitter`
//!   (the upstream stage is not `echo` / `printf`), `stdin-program-herestring-quoted-operand`
//!   (here-string operand is a quoted/escaped word), `stdin-program-foreign-shell`
//!   (here-string fed to a non-POSIX shell), `stdin-program-fd-heredoc-mention`
//!   (a here-document body line mentions an fd an `exec` opened),
//!   `stdin-program-fd-dynamic-spelling` (a read through an fd spelled with an
//!   expansion), `stdin-program-fd-unread-form` (an fd mention in a form the fd
//!   tracker does not read), `stdin-program-fd-unfollowed-shape` (an fd read in a
//!   shape not followed: copy to another fd, competing stdin, reader in a
//!   subshell / function body, ...), `stdin-program-unresolved-wrapper` (upstream
//!   stage behind an exec wrapper on a line that is not that bare pipeline),
//!   `stdin-program-shadowed-emitter` (`echo` / `printf` / `env` / `command` may be
//!   a shell function in the upstream stage).
//!   (`payload.rs:1607` `reanalysis_text` is deliberately NOT a C6 id: its only
//!   caller is `detect.rs:1832`, the unknown-wrapper tail re-analysis, which is
//!   not a stdin-program decision.)
//!
//! Parity oracle (existing tests, NOT duplicated; they keep asserting the
//! verdicts and must stay green through the migration):
//! `tests/stdin_program_to_interpreter_deny_red_20261202.rs`,
//! `tests/unknown_wrapper_stdin_program_red_20261202.rs`,
//! `tests/inline_eval_mirror_closure.rs`, `tests/backlog_6798f47d.rs`,
//! `tests/subagent_heredoc_fp_20261108.rs`, `tests/quoted_heredoc_python_gt_fp_20261107.rs`,
//! `tests/python_stdin_git_string_fp_20261103.rs`,
//! `tests/python_path_join_write_target_reason_20261107.rs`,
//! `tests/stdin_python_write_mode_misattributed_fp_20261113.rs`,
//! `tests/backlog_20261114_*` (zsh -c literal echo, python stdin triple-quoted /
//! no-text / heredoc backtick, json heredoc body, quoted heredoc backtick span)
//! and the `exec N<<<` fd-reader files (`exec 3<<< ... bash <&3`).
//! This file only asserts what they cannot: WHO decides.
//!
//! Known holes are NOT pinned (migration preserves today's verdict, it does not
//! fix it): backlog cb3f42a0 (`cat x.py | foo python` is Allow) and a5520049
//! (`ssh` / `docker exec -i` / `kubectl exec -i` / `at` fed a program on stdin is
//! Allow). No input here touches those shapes.
//!
//! DOES NOT PROVE: the Deny/Ask reason text (and the `Recommended: do not run
//! this.` suffix `recommend_against` appends to the here-string Asks); that the
//! main `takes its program from stdin ... no text to read` Ask / Deny (built in
//! `detect/interpreter.rs`, `detect/interpreter/invocation.rs` and the AST B5
//! layer `detect/ast/b5.rs`, none of them among the 21 counted sites) is
//! migrated: those are NOT asserted here and the catalog count must be re-measured
//! for them; that wrapper nesting (`bash -c`, heredoc, subagent context) still
//! decides after migration (the oracles do); Undetermined handling; that facts
//! extraction covers forms not listed in the rows below.
//! No representative input reaches these ids as the deciding verdict through
//! `detect` today, so this file only proves each is defined with the right
//! decision and that its legacy reason text is gone from the source:
//! `stdin-program-fd-program-denied` (a procsub / fd program is caught first by
//! `split-undeterminable` or by the B5 layer's `reads its program from a file
//! descriptor` Deny), `stdin-program-undetermined` (the group / compound / procsub
//! `why` shapes tried hit B5 or the generic stdin Deny first),
//! `stdin-program-non-literal-emitter` and `stdin-program-unresolved-wrapper` and
//! `stdin-program-shadowed-emitter` (each only fires next to the generic stdin
//! Deny, which wins; every input tried, e.g. `env echo ls | sh`,
//! `echo() { :; }; echo ls | sh`, came out Deny from the generic path),
//! `stdin-program-fd-heredoc-mention` and `stdin-program-fd-unread-form` (inputs
//! tried were Allow or Deny from B5). Rows for the fd ids use an expansion
//! (`<&$((1+2))`) or an fd spelling because the shape IS that: `detect()` does not
//! run the shellexp ban (it is a hook-level gate), so they are reachable here.
//! The unquoted-expansion row likewise contains `$(ls)` by necessity.

use blastguard::detect::detect;
use blastguard::model::Decision;
use blastguard::ruleengine::{Outcome, MIGRATED_FAMILIES};
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

/// Concatenation of every `rules/*.toml` (never passes on an empty read).
fn all_rules_text() -> String {
    let dir = crate_path("rules");
    let mut text = String::new();
    let mut n = 0;
    for ent in fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}")) {
        let p = ent
            .unwrap_or_else(|e| panic!("dir entry in {dir:?}: {e}"))
            .path();
        if p.extension().and_then(|s| s.to_str()) == Some("toml") {
            text.push_str(
                &fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {p:?}: {e}")),
            );
            text.push('\n');
            n += 1;
        }
    }
    assert!(n >= 5, "only {n} rules/*.toml files found");
    text
}

fn id_line_value(l: &str) -> Option<String> {
    let r = l
        .trim()
        .strip_prefix("id")?
        .trim_start()
        .strip_prefix('=')?;
    Some(r.trim().trim_matches('"').to_string())
}

fn defines_id(toml: &str, id: &str) -> bool {
    toml.lines()
        .any(|l| id_line_value(l).as_deref() == Some(id))
}

/// The `decision = "..."` of the rule block that defines `id` (None if the id
/// or its decision line is missing).
fn decision_of(toml: &str, id: &str) -> Option<String> {
    let mut in_block = false;
    for l in toml.lines() {
        let t = l.trim();
        if t == "[[rule]]" {
            in_block = false;
        }
        if id_line_value(l).as_deref() == Some(id) {
            in_block = true;
            continue;
        }
        if in_block {
            if let Some(r) = t.strip_prefix("decision") {
                let r = r.trim_start().strip_prefix('=')?;
                return Some(r.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
}

/// (command, expected rule id). Each row is Deny today via the legacy sites.
const DENY_ROWS: &[(&str, &str)] = &[(
    "cat /tmp/cmds.txt | xargs -I{} sh -c '{}'",
    "stdin-program-xargs-program-text",
)];

/// Ask today via the legacy sites (each observed Ask through `detect` at
/// 579dfcc4a; the id is the one the migrated rule must carry).
const ASK_ROWS: &[(&str, &str)] = &[
    ("cat /tmp/l | xargs sh", "stdin-program-xargs-unreadable"),
    (
        "echo ls | source -x /dev/stdin",
        "stdin-program-source-option",
    ),
    ("echo ls | bash --foo=bar", "stdin-program-shell-option"),
    (
        "echo ls | python3 --foo",
        "stdin-program-interpreter-option",
    ),
    ("echo \"a\" $(ls) | sh", "stdin-program-unquoted-expansion"),
    ("printf '%q' ls | sh", "stdin-program-printf-unevaluable"),
    ("bash <<< a'b'", "stdin-program-herestring-quoted-operand"),
    ("fish <<< 'ls'", "stdin-program-foreign-shell"),
    (
        "exec 3<<< 'echo hi'; cat <&$((1+2))",
        "stdin-program-fd-dynamic-spelling",
    ),
    (
        "exec 3<<< 'echo hi'; echo hi >&3",
        "stdin-program-fd-unfollowed-shape",
    ),
    (
        "exec 3<<< 'echo hi'; f() { bash <&3; }; f",
        "stdin-program-fd-unfollowed-shape",
    ),
];

const ALL_IDS: &[&str] = &[
    "stdin-program-xargs-program-text",
    "stdin-program-fd-program-denied",
    "stdin-program-xargs-unreadable",
    "stdin-program-undetermined",
    "stdin-program-source-option",
    "stdin-program-shell-option",
    "stdin-program-interpreter-option",
    "stdin-program-unquoted-expansion",
    "stdin-program-printf-unevaluable",
    "stdin-program-non-literal-emitter",
    "stdin-program-herestring-quoted-operand",
    "stdin-program-foreign-shell",
    "stdin-program-fd-heredoc-mention",
    "stdin-program-fd-dynamic-spelling",
    "stdin-program-fd-unread-form",
    "stdin-program-fd-unfollowed-shape",
    "stdin-program-unresolved-wrapper",
    "stdin-program-shadowed-emitter",
];

const DENY_IDS: &[&str] = &[
    "stdin-program-xargs-program-text",
    "stdin-program-fd-program-denied",
];

/// Sanity (not RED): every `DENY_ROWS` input is Deny and every `ASK_ROWS`
/// input is Ask through the real `detect` today, so the RED tests below fail
/// for WHO-decides, not for a mistyped input. A correct migration keeps these
/// verdicts, so this stays true before and after.
#[test]
fn rows_have_their_verdict_through_detect() {
    let mut bad = Vec::new();
    for (cmd, _) in DENY_ROWS {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if !matches!(d, Decision::Deny(_)) {
            bad.push(format!("{cmd:?}: want Deny, got {d:?}"));
        }
    }
    for (cmd, _) in ASK_ROWS {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if !matches!(d, Decision::Ask(_)) {
            bad.push(format!("{cmd:?}: want Ask, got {d:?}"));
        }
    }
    assert!(bad.is_empty(), "inputs with the wrong verdict: {bad:#?}");
}

/// Near-miss controls (not RED): shapes that are NOT a stdin-fed unreadable
/// program stay Allow through `detect` (observed Allow at 579dfcc4a; a correct
/// migration must keep them Allow).
#[test]
fn near_miss_controls_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "echo ls | sh",
        "printf '%s\\n' ls | sh",
        "{ echo ls; } | sh",
        "cat /tmp/cmds.txt | xargs -I{} echo {}",
        "exec 3<<< 'echo hi'; cat <&3",
    ] {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if !matches!(d, Decision::Allow) {
            bad.push(format!("{cmd:?}: {d:?}"));
        }
    }
    assert!(bad.is_empty(), "controls not Allow: {bad:#?}");
}

/// Controls (not RED): the engine alone (legacy Allow) never attributes a
/// stdin-program rule to a near-miss.
#[test]
fn near_miss_controls_are_not_engine_denied() {
    for cmd in [
        "echo ls | sh",
        "printf '%s\\n' ls | sh",
        "exec 3<<< 'echo hi'; cat <&3",
    ] {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Allow) && diff.is_none(),
            "{cmd:?}: engine must stay silent; final={fin:?}"
        );
    }
}

/// RED until the migration: the family is migrated and has its rule file.
#[test]
#[ignore = "RED until mig-c6-stdin-program"]
fn stdin_program_family_is_migrated_with_rule_file() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    assert!(
        fams.contains("StdinProgram"),
        "Family::StdinProgram is not in MIGRATED_FAMILIES: {fams}"
    );
    let f = crate_path("rules/stdin_program.toml");
    assert!(f.is_file(), "rules/stdin_program.toml does not exist");
    let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
    assert!(
        text.contains("tool = \"stdin_program\""),
        "rules/stdin_program.toml has no `tool = \"stdin_program\"` match"
    );
}

/// RED until the migration: every fixed id is defined with the right decision.
#[test]
#[ignore = "RED until mig-c6-stdin-program"]
fn every_stdin_program_rule_id_defined_with_right_decision() {
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for id in ALL_IDS {
        let want = if DENY_IDS.contains(id) { "deny" } else { "ask" };
        if !defines_id(&toml, id) {
            bad.push(format!("{id}: not defined"));
        } else if decision_of(&toml, id).as_deref() != Some(want) {
            bad.push(format!(
                "{id}: decision {:?}, want {want:?}",
                decision_of(&toml, id)
            ));
        }
    }
    assert!(bad.is_empty(), "rule id problems: {bad:#?}");
}

/// RED until the migration: with legacy saying Allow, the ENGINE alone denies
/// each representative input, attributed to the fixed rule id.
#[test]
#[ignore = "RED until mig-c6-stdin-program"]
fn each_stdin_program_deny_form_denied_by_engine_rule_with_fixed_id() {
    let toml = all_rules_text();
    for (cmd, want_id) in DENY_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Deny(_)),
            "{cmd:?}: engine must Deny when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        assert!(
            matches!(diff.engine, Outcome::Covered(Decision::Deny(_))),
            "{cmd:?}: engine outcome must be Covered(Deny); got {:?}",
            diff.engine
        );
        assert_eq!(
            diff.rule_id.as_deref(),
            Some(*want_id),
            "{cmd:?}: wrong rule id"
        );
        assert!(
            defines_id(&toml, want_id),
            "{cmd:?}: rule id {want_id:?} is not defined in any rules/*.toml"
        );
    }
}

/// RED until the migration: each Ask-deciding input is decided by the engine
/// as Covered(Ask) with the fixed rule id.
#[test]
#[ignore = "RED until mig-c6-stdin-program"]
fn each_stdin_program_ask_form_asked_by_engine_rule_with_fixed_id() {
    let toml = all_rules_text();
    for (cmd, want_id) in ASK_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Ask(_)),
            "{cmd:?}: engine must Ask when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        assert!(
            matches!(diff.engine, Outcome::Covered(Decision::Ask(_))),
            "{cmd:?}: engine outcome must be Covered(Ask); got {:?}",
            diff.engine
        );
        assert_eq!(
            diff.rule_id.as_deref(),
            Some(*want_id),
            "{cmd:?}: wrong rule id"
        );
        assert!(
            defines_id(&toml, want_id),
            "{cmd:?}: rule id {want_id:?} is not defined in any rules/*.toml"
        );
    }
}

/// RED until the migration: the legacy C6 sites no longer construct the
/// Decision (their distinctive reason text is gone from the source). One
/// needle per counted site, each a single source line of that site's literal.
#[test]
#[ignore = "RED until mig-c6-stdin-program"]
fn legacy_stdin_program_sites_removed() {
    let mut left = Vec::new();
    let mut check = |file: &str, needles: &[&str]| {
        let src = read_src(file);
        for n in needles {
            if src.contains(n) {
                left.push(format!("{file} still contains {n:?}"));
            }
        }
    };
    check(
        "src/detect/payload/stdin_program_shape.rs",
        &[
            "hands its input items to",
            "input fed to an interpreter as its program is denied, not asked",
        ],
    );
    check(
        "src/detect/payload.rs",
        &[
            "a program fed to an interpreter from an fd is denied, not asked",
            "whether the sourced file is that stdin",
            "tell whether the shell runs that stdin or a script file",
            "tell whether the interpreter runs that stdin or a script file",
            "emits the output of an unquoted",
            "and the printf stage piping into it",
            "is not a literal emitter",
            "is a quoted/escaped word blastguard does not",
            "is not a POSIX shell",
        ],
    );
    check(
        "src/detect/payload/exec_fds.rs",
        &[
            "the here-document line `{}` mentions fd {n}",
            "reads an fd spelled with an expansion",
            "in a form blastguard does not read",
            "reads fd {n} in a shape blastguard does not follow",
            "reads fd {n}, which an `exec` on this line opens on literal text",
        ],
    );
    check(
        "src/detect/payload/upstream_stage.rs",
        &["runs through an exec wrapper, and the line"],
    );
    check(
        "src/detect/payload/function_shadow.rs",
        &["may be a shell function or alias defined on"],
    );
    assert!(left.is_empty(), "legacy C6 sites remain: {left:#?}");
}
