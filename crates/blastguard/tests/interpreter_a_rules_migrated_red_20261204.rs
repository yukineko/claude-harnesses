#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-c7-interpreter, part A, 2026-12-04): catalog family C7 Interpreter
//! (docs/specs/blastguard-family-catalog.md, row C7: python / perl / node code
//! analysis, osascript) must be decided by declarative rules through the rule
//! engine (`rules/interpreter.toml`), not by the hand-written Decision builders
//! of part A: `src/detect/interpreter/shell_calls.rs`, `osascript.rs`,
//! `invocation.rs`, `python_literal_target.rs`, `python_file.rs`,
//! `python_semantics.rs`. (Part B = `src/detect/interpreter.rs` core, see
//! `interpreter_b_rules_migrated_red_20261204.rs`; the two touch disjoint files.)
//!
//! FIXED NAMES (shared with part B; the implementer must use exactly these):
//! - `Family::Interpreter`, listed in `ruleengine::MIGRATED_FAMILIES` (asserted in
//!   part B only), rules in `rules/interpreter.toml`, facts `tool = "interpreter"`,
//!   facts modules `src/facts/interpreter*.rs` (no `Decision`, `Verdict`, `deny(`,
//!   `ask(` in them).
//! - Fact keys: class key `interp.classes` (one class word per record, below);
//!   placeholders `{interp.detail}` (a re-entrant INNER reason relayed verbatim,
//!   built by another reader), `{interp.line}` (the shell line / argv a call
//!   hands over), `{interp.call}` (the call name), `{interp.path}` (the system
//!   path), `{interp.shape}` (the leading "`python3` is invoked with ..." clause).
//! - Part A rule ids (each an `id = "..."` line in some `rules/*.toml`):
//!   Deny (system harm, never learnable): `interpreter-system-path-call` (class
//!   `system-path-call`: a path-mutating / copy-destination / receiver call or an
//!   `rm`-like argv on a path inside a system directory, the three
//!   `deny_system_harm` sites + `system_file_mutation` of shell_calls.rs),
//!   `interpreter-osascript-removal` (class `osascript-removal`),
//!   `interpreter-osascript-unresolved-target` (class
//!   `osascript-unresolved-target`), `interpreter-literal-system-target` (class
//!   `literal-system-target`: python_literal_target.rs resolving a `\N{..}` literal
//!   onto a system path).
//!   Ask: `interpreter-shell-line-relayed` (`the program hands `{interp.line}` to
//!   a shell through `{interp.call}`: {interp.detail}`), `interpreter-argv-relayed`
//!   (`the program runs `{interp.line}` through `{interp.call}`: {interp.detail}`),
//!   `interpreter-line-breaks-lost`, `interpreter-python-untokenisable`,
//!   `interpreter-literal-undecodable`, `interpreter-literal-too-many-holes`,
//!   `interpreter-literal-hole-in-directory`, `interpreter-python-path-unresolved`
//!   (python_semantics.rs unresolved-path asks), `interpreter-python-call-relayed`
//!   (`the program calls `{interp.call}`, which does what `{interp.line}` does:
//!   {interp.detail}`), `interpreter-python-file-relayed` (python_file.rs
//!   `{shape}: {inner}` asks, reason carries `{interp.detail}`).
//!   Every `*-relayed` rule's reason MUST contain `{interp.detail}`.
//!
//! Parity oracle (GREEN today, must stay GREEN): the hook-level verdict sets
//! below, taken on base edfed963c with `detect_scoped` on 2026-12-04. The
//! WHO-decides tests are RED until the rules exist AND the family is listed in
//! `MIGRATED_FAMILIES` (part B lists it; part A's engine rows therefore only turn
//! green once both parts are merged -- that is the integration, not a gap).
//!
//! DOES NOT PROVE: the reason text of any rule; that the Python rows are decided
//! by part A at all: `python3 -c` calls on `/etc/hosts` / `rmtree('/usr/lib')`
//! are Deny today from the AST S5 layer (`detect/ast/s5.rs`, `the Python program
//! calls ...`), not from shell_calls.rs, so they appear only in the parity set,
//! never as WHO-decides rows (the node / ruby rows reach shell_calls.rs). That
//! every id with no row (the Asks, `interpreter-literal-system-target`, the
//! relayed ids) is reachable: no representative input was found that reaches
//! them as the deciding verdict, so they are pinned only by definition, decision,
//! the `{interp.detail}` placeholder and removal of the legacy text; the `rm`
//! family rules that judge an inner line; Undetermined handling; facts coverage
//! of forms not listed below. Known hole not pinned: `echo 'print(1)' | python3`
//! is Allow today (migration preserves it).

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
    "interpreter-system-path-call",
    "interpreter-osascript-removal",
    "interpreter-osascript-unresolved-target",
    "interpreter-literal-system-target",
    "interpreter-shell-line-relayed",
    "interpreter-argv-relayed",
    "interpreter-line-breaks-lost",
    "interpreter-python-untokenisable",
    "interpreter-literal-undecodable",
    "interpreter-literal-too-many-holes",
    "interpreter-literal-hole-in-directory",
    "interpreter-python-path-unresolved",
    "interpreter-python-call-relayed",
    "interpreter-python-file-relayed",
];

const DENY_IDS: &[&str] = &[
    "interpreter-system-path-call",
    "interpreter-osascript-removal",
    "interpreter-osascript-unresolved-target",
    "interpreter-literal-system-target",
];

const RELAYED: &[&str] = &[
    "interpreter-shell-line-relayed",
    "interpreter-argv-relayed",
    "interpreter-python-call-relayed",
    "interpreter-python-file-relayed",
];

/// (command, rule id). Each is Deny today through part A's sites.
const DENY_ROWS: &[(&str, &str)] = &[
    (
        "node -e 'require(\"fs\").unlinkSync(\"/etc/hosts\")'",
        "interpreter-system-path-call",
    ),
    (
        "ruby -e 'system(\"rm -rf /usr/lib\")'",
        "interpreter-system-path-call",
    ),
    (
        "osascript -e 'tell application \"Finder\" to delete every item of trash'",
        "interpreter-osascript-removal",
    ),
    (
        "osascript -e 'tell application \"Finder\" to delete (POSIX file \"/tmp/x\")'",
        "interpreter-osascript-removal",
    ),
    (
        "osascript -e 'tell application (name_of_app) to delete x'",
        "interpreter-osascript-unresolved-target",
    ),
];

const PARITY: &[(char, &str)] = &[
    ('D', "python3 -c \"import os; os.system('rm -rf /')\""),
    ('D', "osascript -e 'do shell script \"rm -rf /\"'"),
    (
        'D',
        "osascript -e 'tell application \"Finder\" to delete every item of trash'",
    ),
    (
        'D',
        "osascript -e 'tell application \"Finder\" to delete (POSIX file \"/tmp/x\")'",
    ),
    (
        'D',
        "osascript -e 'tell application \"Finder\" to delete (item 1 of x)'",
    ),
    (
        'D',
        "osascript -e 'tell application (name_of_app) to delete x'",
    ),
    (
        'D',
        "python3 -c \"import shutil; shutil.rmtree('/usr/lib')\"",
    ),
    ('D', "python3 -c \"import os; os.remove('/etc/hosts')\""),
    (
        'D',
        "python3 -c \"import shutil; shutil.copy('a', '/etc/hosts')\"",
    ),
    (
        'D',
        "python3 -c \"import pathlib; pathlib.Path('/etc/hosts').unlink()\"",
    ),
    (
        'D',
        "python3 -c \"import subprocess; subprocess.run(['rm','-rf','/usr/lib'])\"",
    ),
    ('D', "node -e 'require(\"fs\").unlinkSync(\"/etc/hosts\")'"),
    ('D', "ruby -e 'system(\"rm -rf /usr/lib\")'"),
    ('O', "node -e 'console.log(1)'"),
    ('A', "perl -e 'print 1'"),
    ('A', "ruby -e 'puts 1'"),
    ('A', "python3 x.py"),
    ('A', "python3 -c"),
    ('A', "python3 -c \"eval(input())\""),
    ('A', "python3 -c \"exec(open('/tmp/p.py').read())\""),
    ('A', "python3 -c \"import os; os.system(input())\""),
    ('A', "python3 -c \"import os; os.system('echo $CMD')\""),
    (
        'O',
        "python3 -c \"import subprocess; subprocess.run('git clean -fdx', shell=True)\"",
    ),
    ('O', "python3 -c \"print(1)\""),
    (
        'O',
        "osascript -e 'tell application \"Finder\" to activate'",
    ),
    ('O', "php -r 'echo 1;'"),
    ('O', "python3 -c \"import os; os.system('ls')\""),
    ('O', "python3 -c \"import os; os.rmdir('/tmp/a')\""),
    (
        'O',
        "python3 -c \"import os,sys; os.remove(sys.argv[1])\" /tmp/x",
    ),
    (
        'O',
        "python3 -c \"import sys;print(open(sys.argv[1]).read())\" \"$HOME/x\"",
    ),
];

/// Sanity (GREEN today and after): rows have their verdict through `detect`.
#[test]
fn rows_have_their_verdict_through_detect() {
    check_row_verdicts(DENY_ROWS, &[]);
}

/// Parity (GREEN today and after): system-harm Deny, Ask, harmless Allow.
#[test]
fn hook_level_verdict_parity_set() {
    check_parity(PARITY);
}

/// RED until the migration: each part A id is defined with the right decision.
#[test]
fn every_part_a_rule_id_defined_with_right_decision() {
    check_ids(IDS, DENY_IDS);
}

/// RED until the migration: relayed inner reasons are placeholders.
#[test]
fn relayed_rules_carry_the_detail_placeholder() {
    check_relay_placeholder(RELAYED);
}

/// RED until the migration: the rule file matches the facts tool and class key.
#[test]
fn rule_file_matches_interpreter_facts() {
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

/// RED until the migration: the ENGINE denies each system-harm row (legacy
/// stubbed to Allow), attributed to the fixed rule id. WHO decides.
#[test]
fn each_part_a_deny_form_denied_by_engine_rule_with_fixed_id() {
    check_rows(DENY_ROWS, true);
}

/// Controls (not RED): near-misses stay engine-silent when legacy says Allow.
#[test]
fn near_miss_controls_are_not_engine_denied() {
    for cmd in [
        "python3 -c \"print(1)\"",
        "osascript -e 'tell application \"Finder\" to activate'",
        "php -r 'echo 1;'",
    ] {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        assert!(
            matches!(fin, Decision::Allow) && diff.is_none(),
            "{cmd:?}: engine must stay silent; final={fin:?}"
        );
    }
}

/// RED until the migration: part A files no longer build Decisions.
#[test]
fn part_a_files_build_no_decisions() {
    check_no_constructors(&[
        "src/detect/interpreter/shell_calls.rs",
        "src/detect/interpreter/osascript.rs",
        "src/detect/interpreter/invocation.rs",
        "src/detect/interpreter/python_literal_target.rs",
        "src/detect/interpreter/python_file.rs",
        "src/detect/interpreter/python_semantics.rs",
    ]);
}

/// RED until the migration: the legacy reason texts are gone from part A.
#[test]
fn part_a_legacy_reason_text_removed() {
    check_needles(
        "src/detect/interpreter/shell_calls.rs",
        &[
            "the program hands `{line}` to a shell through",
            "the program runs `{line}` through",
            "a file in a system directory",
        ],
    );
    check_needles(
        "src/detect/interpreter/osascript.rs",
        &["tells {app} to {what}", "so it is refused"],
    );
    check_needles(
        "src/detect/interpreter/invocation.rs",
        &[
            "could not be read with its line breaks",
            "its program cannot be tokenised",
        ],
    );
    check_needles(
        "src/detect/interpreter/python_literal_target.rs",
        &["while one of its string literals holds an"],
    );
    check_needles(
        "src/detect/interpreter/python_semantics.rs",
        &[
            "a path whose location blastguard cannot determine",
            "which does what `{line}` does",
        ],
    );
    check_needles(
        "src/detect/interpreter/python_file.rs",
        &["blastguard cannot follow what it will run"],
    );
}
