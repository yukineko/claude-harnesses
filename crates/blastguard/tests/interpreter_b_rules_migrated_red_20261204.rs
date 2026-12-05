#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-c7-interpreter, part B, 2026-12-04): catalog family C7 Interpreter
//! (docs/specs/blastguard-family-catalog.md, row C7) core must be decided by
//! declarative rules through the rule engine (`rules/interpreter.toml`), not by
//! the hand-written Decision builders in `src/detect/interpreter.rs`:
//! `protected_operand_ask`, `interpreter_program_verdict`,
//! `interpreter_code_verdict` (and its `interpreter_code_verdict_in_budget`
//! worker) and the `recommend_against` suffix calls. (Part A = the six files
//! under `src/detect/interpreter/`, see `interpreter_a_rules_migrated_red_20261204.rs`.)
//!
//! FIXED NAMES (shared with part A; the implementer must use exactly these):
//! - `Family::Interpreter`, listed in `ruleengine::MIGRATED_FAMILIES` (asserted
//!   HERE only), rules in `rules/interpreter.toml`, facts `tool = "interpreter"`,
//!   facts modules `src/facts/interpreter*.rs` (no `Decision`, `Verdict`,
//!   `deny(`, `ask(` in them).
//! - Fact keys: class key `interp.classes`; placeholders `{interp.detail}` (a
//!   re-entrant INNER reason relayed verbatim), `{interp.shape}` (the leading
//!   "`python3` is invoked with ..." clause), `{interp.head}` (the interpreter
//!   word), `{interp.operand}` (the protected operand / glob), `{interp.call}`
//!   (the destructive call spelling), `{interp.redirect}` (the first undetermined
//!   `>` row).
//! - Part B rule ids (each an `id = "..."` line in some `rules/*.toml`):
//!   Deny: `interpreter-destructive-call` (`{interp.shape}, and it runs
//!   `{interp.call}`, which deletes files or directories outright`),
//!   `interpreter-destructive-string-call` (a quoted string spells the call),
//!   `interpreter-stdin-program-denied` (`{interp.detail}; a program fed to an
//!   interpreter on stdin is denied, not asked (user ruling 2026-12-02)`).
//!   Ask: `interpreter-protected-operand` (`{interp.head}` has no irreversible
//!   operation, but `{interp.operand}` is a protected gate/config path),
//!   `interpreter-protected-glob-prefix` (the glob expands under a protected
//!   directory), `interpreter-protected-glob-opaque` (in-place editor + glob with
//!   no literal prefix), `interpreter-redirect-undetermined` (the `>` finding;
//!   the reason ends with the `recommend_against` suffix text, now data),
//!   `interpreter-inert-literal` (destructive spelling only in inert quoted
//!   literals, backlog 27795e6e), `interpreter-expansion-template` (text carrying
//!   `$..` expanded by the shell before the interpreter sees it),
//!   `interpreter-program-relayed` (an inner reason, carries `{interp.detail}`).
//!
//! Parity oracle (GREEN today, must stay GREEN): the hook-level verdict set
//! below, taken on base edfed963c with `detect_scoped` on 2026-12-04.
//!
//! DOES NOT PROVE: the reason text of any rule; that the ids without a row
//! (`interpreter-destructive-string-call`, `-redirect-undetermined`,
//! `-inert-literal`, `-expansion-template`, `-program-relayed`) are reachable:
//! every representative input tried (`python3 -c "s = 'rm -rf /tmp/a'; print(s)"`,
//! `print(1 > 2)`, `print('$HOME')`) is Allow today, so those ids are pinned
//! only by definition, decision and removal of the legacy text; that the `rm`
//! / git rules judging an inner line still decide after migration; Undetermined
//! handling; facts coverage of forms not listed. Known hole not pinned (migration
//! preserves it): `echo 'print(1)' | python3` is Allow today. The Python
//! system-path Denies are decided by the AST S5 layer, not this core (parity
//! only, in part A).

use blastguard::detect::detect_scoped;
use blastguard::model::Decision;
use blastguard::ruleengine::{Outcome, MIGRATED_FAMILIES};
use blastguard::scope::SafeRoots;
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::path::PathBuf;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

/// Hook-level verdict (the `detect` entry the hook binary calls), with the same
/// roots as `backlog_20261202_sem_stdin_commands.rs`.
fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

fn crate_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel)
}

fn read_src(rel: &str) -> String {
    let s =
        fs::read_to_string(crate_path(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"));
    assert!(!s.trim().is_empty(), "{rel} read empty");
    s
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

/// The value of `key = "..."` in the rule block that defines `id`.
fn field_of(toml: &str, id: &str, key: &str) -> Option<String> {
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
            if let Some(r) = t.strip_prefix(key) {
                if let Some(r) = r.trim_start().strip_prefix('=') {
                    return Some(r.trim().trim_matches('"').to_string());
                }
            }
        }
    }
    None
}

fn decision_of(toml: &str, id: &str) -> Option<String> {
    field_of(toml, id, "decision")
}

fn check_ids(ids: &[&str], deny_ids: &[&str]) {
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for id in ids {
        let want = if deny_ids.contains(id) { "deny" } else { "ask" };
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

/// Every id in `ids` that relays another reader's reason must carry the
/// `{interp.detail}` placeholder.
fn check_relay_placeholder(ids: &[&str]) {
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for id in ids {
        match field_of(&toml, id, "reason") {
            Some(r) if r.contains("{interp.detail}") => {}
            other => bad.push(format!("{id}: reason {other:?} lacks {{interp.detail}}")),
        }
    }
    assert!(bad.is_empty(), "relay placeholder problems: {bad:#?}");
}

fn check_rows(rows: &[(&str, &str)], deny: bool) {
    let toml = all_rules_text();
    for (cmd, want_id) in rows {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        let ok_final = if deny {
            matches!(fin, Decision::Deny(_))
        } else {
            matches!(fin, Decision::Ask(_))
        };
        assert!(
            ok_final,
            "{cmd:?}: engine must decide when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        let ok_eng = if deny {
            matches!(diff.engine, Outcome::Covered(Decision::Deny(_)))
        } else {
            matches!(diff.engine, Outcome::Covered(Decision::Ask(_)))
        };
        assert!(ok_eng, "{cmd:?}: engine outcome wrong: {:?}", diff.engine);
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

/// Sanity: the rows have their verdict through the real `detect` today.
fn check_row_verdicts(deny_rows: &[(&str, &str)], ask_rows: &[(&str, &str)]) {
    let mut bad = Vec::new();
    for (cmd, _) in deny_rows {
        let d = scoped(cmd);
        if !matches!(d, Decision::Deny(_)) {
            bad.push(format!("{cmd:?}: want Deny, got {d:?}"));
        }
    }
    for (cmd, _) in ask_rows {
        let d = scoped(cmd);
        if !matches!(d, Decision::Ask(_)) {
            bad.push(format!("{cmd:?}: want Ask, got {d:?}"));
        }
    }
    assert!(bad.is_empty(), "inputs with the wrong verdict: {bad:#?}");
}

/// Parity: (kind, command) with kind D(eny) / A(sk) / O (Allow) as observed on
/// base edfed963c (2026-12-04, `detect_scoped`).
fn check_parity(set: &[(char, &str)]) {
    let mut bad = Vec::new();
    for (k, cmd) in set {
        let d = scoped(cmd);
        let ok = match k {
            'D' => matches!(d, Decision::Deny(_)),
            'A' => matches!(d, Decision::Ask(_)),
            _ => matches!(d, Decision::Allow),
        };
        if !ok {
            bad.push(format!("{cmd:?}: want {k}, got {d:?}"));
        }
    }
    assert!(bad.is_empty(), "parity drift: {bad:#?}");
}

/// Facts modules (`src/facts/interpreter*.rs`) observe; they never decide.
fn check_facts_files() {
    let dir = crate_path("src/facts");
    let mut n = 0;
    for ent in fs::read_dir(&dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}")) {
        let p = ent.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        if name.starts_with("interpreter") && name.ends_with(".rs") {
            n += 1;
            let s = fs::read_to_string(&p).unwrap();
            for bad in ["Decision", "Verdict", "deny(", "ask("] {
                assert!(
                    !s.contains(bad),
                    "{name} contains {bad:?}: facts must not decide"
                );
            }
        }
    }
    assert!(n >= 1, "no src/facts/interpreter*.rs exists");
}

fn check_no_constructors(files: &[&str]) {
    let mut left = Vec::new();
    for f in files {
        let s = read_src(f);
        for n in [
            "Decision::deny(",
            "Decision::ask(",
            "Decision::deny_system_harm(",
        ] {
            if s.contains(n) {
                left.push(format!("{f} still builds a Decision via {n}"));
            }
        }
    }
    assert!(left.is_empty(), "legacy C7 sites remain: {left:#?}");
}

fn check_needles(file: &str, needles: &[&str]) {
    let s = read_src(file);
    let left: Vec<String> = needles
        .iter()
        .filter(|n| s.contains(**n))
        .map(|n| format!("{file} still contains {n:?}"))
        .collect();
    assert!(left.is_empty(), "legacy C7 reason text remains: {left:#?}");
}

const IDS: &[&str] = &[
    "interpreter-destructive-call",
    "interpreter-destructive-string-call",
    "interpreter-stdin-program-denied",
    "interpreter-protected-operand",
    "interpreter-protected-glob-prefix",
    "interpreter-protected-glob-opaque",
    "interpreter-redirect-undetermined",
    "interpreter-inert-literal",
    "interpreter-expansion-template",
    "interpreter-program-relayed",
];

const DENY_IDS: &[&str] = &[
    "interpreter-destructive-call",
    "interpreter-destructive-string-call",
    "interpreter-stdin-program-denied",
];

const DENY_ROWS: &[(&str, &str)] = &[
    (
        "perl -e 'unlink \"/etc/hosts\"'",
        "interpreter-destructive-call",
    ),
    (
        "python3 -c \"import shutil; shutil.rmtree(input())\"",
        "interpreter-destructive-call",
    ),
    ("python3 < prog.py", "interpreter-stdin-program-denied"),
];

const ASK_ROWS: &[(&str, &str)] = &[
    (
        "perl -i -pe 's/x//' .githooks/pre-commit",
        "interpreter-protected-operand",
    ),
    (
        "perl -i -pe 's/x//' .githooks/pre-*",
        "interpreter-protected-glob-prefix",
    ),
    ("perl -i -pe 's/x//' *", "interpreter-protected-glob-opaque"),
];

const PARITY: &[(char, &str)] = &[
    ('D', "python3 -c \"import os; os.system('rm -rf /')\""),
    ('D', "perl -e 'unlink \"/etc/hosts\"'"),
    ('D', "python3 -c \"import shutil; shutil.rmtree(input())\""),
    (
        'D',
        "python3 -c \"import pathlib; pathlib.Path(input()).unlink()\"",
    ),
    ('D', "python3 < prog.py"),
    ('A', "perl -i -pe 's/x//' .githooks/pre-commit"),
    ('A', "perl -i -pe 's/x//' .githooks/pre-*"),
    ('A', "perl -i -pe 's/x//' *"),
    // Re-anchored A -> D (backlog 56e92fdf, 0.2.1379): a perl `system` call is
    // unjudged code, now Deny (stricter; ruling 2026-12-04: output Ask hardens to Deny).
    ('D', "perl -e 'system(\"git\", \"push\", \"--force\")'"),
    ('A', "node -e 'console.log(1)'"),
    ('A', "perl -e 'print 1'"),
    ('A', "python3 -c \"import os; os.system(input())\""),
    ('A', "python3 -c \"import os; os.system('rm -rf /tmp/a')\""),
    (
        'A',
        "node -e 'require(\"child_process\").execSync(\"git clean -fdx\")'",
    ),
    ('O', "python3 -c \"print(1)\""),
    ('O', "python3 -c \"s = 'rm -rf /tmp/a'; print(s)\""),
    ('O', "python3 -c \"print(1 > 2)\""),
    ('O', "python3 -c \"print('$HOME')\""),
    ('O', "echo 'print(1)' | python3"),
];

/// Sanity (GREEN today and after): rows have their verdict through `detect`.
#[test]
fn rows_have_their_verdict_through_detect() {
    check_row_verdicts(DENY_ROWS, ASK_ROWS);
}

/// Parity (GREEN today and after): system-harm Deny, Ask, harmless Allow.
#[test]
fn hook_level_verdict_parity_set() {
    check_parity(PARITY);
}

/// RED until the migration: every part B id is defined with the right decision.
#[test]
fn every_part_b_rule_id_defined_with_right_decision() {
    check_ids(IDS, DENY_IDS);
    check_relay_placeholder(&["interpreter-program-relayed"]);
}

/// RED until the migration: family migrated, rule file and facts match.
#[test]
fn interpreter_family_is_migrated_with_rule_file() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    assert!(
        fams.contains("Interpreter"),
        "Family::Interpreter is not in MIGRATED_FAMILIES: {fams}"
    );
    let f = crate_path("rules/interpreter.toml");
    assert!(f.is_file(), "rules/interpreter.toml does not exist");
    let text = fs::read_to_string(&f).unwrap();
    assert!(
        text.contains("tool = \"interpreter\""),
        "no `tool = \"interpreter\"` match"
    );
    assert!(
        text.contains("\"interp.classes\""),
        "no `interp.classes` key in a match"
    );
    check_facts_files();
}

/// RED until the migration: the ENGINE denies each Deny row (legacy stubbed to
/// Allow), attributed to the fixed rule id. WHO decides.
#[test]
fn each_part_b_deny_form_denied_by_engine_rule_with_fixed_id() {
    check_rows(DENY_ROWS, true);
}

/// RED until the migration: the ENGINE asks for each Ask row.
#[test]
fn each_part_b_ask_form_asked_by_engine_rule_with_fixed_id() {
    check_rows(ASK_ROWS, false);
}

/// Controls (not RED): near-misses stay engine-silent when legacy says Allow.
#[test]
fn near_miss_controls_are_not_engine_denied() {
    for cmd in [
        "python3 -c \"print(1)\"",
        "perl -i -pe 's/x//' notes.txt",
        "php -r 'echo 1;'",
    ] {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Allow) && diff.is_none(),
            "{cmd:?}: engine must stay silent; final={fin:?}"
        );
    }
}

/// Body of `fn <name>` up to the first column-0 closing brace.
fn fn_body(src: &str, name: &str) -> String {
    let needle = format!("fn {name}(");
    let start = src
        .find(&needle)
        .unwrap_or_else(|| panic!("`{needle}` not found in src/detect/interpreter.rs"));
    let rest = &src[start..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    rest[..end].to_string()
}

/// RED until the migration: the core functions build no Decisions and the
/// `recommend_against` suffix is no longer applied in code.
#[test]
fn core_functions_build_no_decisions() {
    let src = read_src("src/detect/interpreter.rs");
    let mut left = Vec::new();
    for f in [
        "protected_operand_ask",
        "interpreter_program_verdict",
        "interpreter_code_verdict",
        "interpreter_code_verdict_in_budget",
    ] {
        let body = fn_body(&src, f);
        for n in [
            "Decision::deny(",
            "Decision::ask(",
            "Decision::deny_system_harm(",
            "recommend_against(",
        ] {
            if body.contains(n) {
                left.push(format!("fn {f} still contains {n}"));
            }
        }
    }
    assert!(left.is_empty(), "legacy C7 core sites remain: {left:#?}");
}

/// RED until the migration: the legacy reason texts are gone from the core.
#[test]
fn core_legacy_reason_text_removed() {
    check_needles(
        "src/detect/interpreter.rs",
        &[
            "has no irreversible operation in it, but",
            "could not test whether it expands",
            "that a shell would read as a redirect",
            "a program fed to an interpreter on stdin is denied",
            "which deletes files or directories",
            "if that string is run as code",
        ],
    );
}
