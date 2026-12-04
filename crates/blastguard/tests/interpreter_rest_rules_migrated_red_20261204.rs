#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-c7-rest, 2026-12-04): the sites of catalog family C7 Interpreter
//! that parts A (78ad4190b) and B (090e8d15f) left behind. Inventory (grep for
//! `Decision::deny(` / `Decision::ask(` / `Decision::deny_system_harm(` /
//! `recommend_against(` / `Decision::{Deny,Ask}(format!/"..")` under
//! `src/detect/interpreter.rs` and `src/detect/interpreter/**`, minus
//! `unit_tests.rs`) at main 61f0a9e34:
//!
//! - `interpreter/python_semantics/values.rs` `under_verdict`: 4 builders
//!   (lines 103 unresolvable path, 110 top-of-tree/dot-named entries,
//!   117 protected root, 132 inner shell-line reason relayed behind the call).
//! - `interpreter/python_semantics/method_refs.rs` `escaped` (line 347):
//!   1 builder (a path-method reference that is stored/passed/looked up).
//! - `interpreter/judge.rs` lines 18 / 21: the engine bridge's fail-closed
//!   fallback Deny (NotCovered / Undetermined). This is the restrictive-side
//!   resolution of "no rule decided", NOT a verdict about a command, and it is
//!   the only place allowed to build a `Decision` in the C7 files; it is
//!   deliberately excluded from the source scan below.
//!
//! Every other `Decision::Deny(_)` / `Decision::Ask(_)` hit in the C7 files is a
//! pattern match that forwards an inner decision (not a constructor) and is
//! already routed through `judge` with a `*-relayed` class.
//!
//! FIXED NAMES (the implementer must use exactly these): rule ids, all
//! `decision = "ask"`, `tool = "interpreter"`, in `rules/interpreter.toml`:
//! `interpreter-under-path-unresolved`, `interpreter-under-tree-top-hidden`,
//! `interpreter-under-protected-root`, `interpreter-under-inner-relayed`
//! (reason carries `{interp.detail}`), `interpreter-path-ref-escaped`.
//! Placeholders: `{interp.call}`, `{interp.root}`, `{interp.line}`,
//! `{interp.detail}`, `{interp.what}`. Reason texts are byte-identical to today's
//! apart from the placeholders (the static fragments below are checked).
//!
//! NOT PINNED (honest scope): NO behaviour rows. I (the test writer) could not
//! observe an input that reaches `under_verdict` as the deciding verdict (the
//! probe was refused by the PreToolUse hook), so every rule is pinned only by
//! definition, decision, text fragments and removal of the legacy builders; the
//! judge.rs fallback is not pinned either. The implementer's parity evidence must
//! come from the existing unit tests in `src/detect/interpreter/unit_tests.rs`.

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
        if !out.is_empty() && l.trim() == "[[rule]]" {
            break;
        }
        out.push((*l).to_string());
    }
    Some(out)
}

fn field_of(toml: &str, id: &str, key: &str) -> Option<String> {
    let blk = block_of(toml, id)?;
    for l in blk {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                return Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

/// Static fragments of each reason (placeholders removed), exactly as built today
/// (Rust `\`-newline continuations already joined).
struct Rule {
    id: &'static str,
    fragments: &'static [&'static str],
    placeholders: &'static [&'static str],
}

const RULES: &[Rule] = &[
    Rule {
        id: "interpreter-under-path-unresolved",
        fragments: &[
            "the program calls `",
            "` on a path blastguard cannot resolve statically — it cannot tell whether that \
removes or overwrites something irreversible",
        ],
        placeholders: &["{interp.call}"],
    },
    Rule {
        id: "interpreter-under-tree-top-hidden",
        fragments: &[
            "the program calls `",
            "` on paths it gets by listing the top of the working tree, dot-named entries \
included — that can name `.git`, `.githooks` or `.claude`, so blastguard cannot vouch for it",
        ],
        placeholders: &["{interp.call}"],
    },
    Rule {
        id: "interpreter-under-protected-root",
        fragments: &[
            "the program calls `",
            "` on paths it gets by iterating `",
            "`, which holds protected gate/config paths",
        ],
        placeholders: &["{interp.call}", "{interp.root}"],
    },
    Rule {
        id: "interpreter-under-inner-relayed",
        fragments: &[
            "the program calls `",
            "` on paths it gets by iterating `",
            "`, which does what `",
            "` does: ",
        ],
        placeholders: &[
            "{interp.call}",
            "{interp.root}",
            "{interp.line}",
            "{interp.detail}",
        ],
    },
    Rule {
        id: "interpreter-path-ref-escaped",
        fragments: &[
            "the program uses `",
            "` other than by calling it directly (it is stored, passed or looked up) — \
blastguard cannot see which path it is applied to, so it cannot tell whether that removes, \
overwrites or re-permissions something irreversible",
        ],
        placeholders: &["{interp.what}"],
    },
];

/// Every fixed rule id is defined, `decision = "ask"`, `tool = "interpreter"`,
/// carries the legacy fragments in order and its placeholders.
#[test]
fn rest_rules_defined_as_ask_with_legacy_text() {
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for r in RULES {
        let Some(blk) = block_of(&toml, r.id) else {
            bad.push(format!("{}: not defined in rules/*.toml", r.id));
            continue;
        };
        if field_of(&toml, r.id, "decision").as_deref() != Some("ask") {
            bad.push(format!(
                "{}: decision {:?}, want \"ask\"",
                r.id,
                field_of(&toml, r.id, "decision")
            ));
        }
        if !blk.iter().any(|l| l.trim() == "tool = \"interpreter\"") {
            bad.push(format!("{}: missing tool = \"interpreter\"", r.id));
        }
        let Some(reason) = field_of(&toml, r.id, "reason") else {
            bad.push(format!("{}: no reason", r.id));
            continue;
        };
        let mut from = 0usize;
        for f in r.fragments {
            match reason[from..].find(f) {
                Some(i) => from += i + f.len(),
                None => {
                    bad.push(format!("{}: reason lacks fragment {f:?} in order", r.id));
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
    assert!(bad.is_empty(), "rest-of-C7 rule problems: {bad:#?}");
}

/// Source with full-line `//` comments removed (doc text may mention builders).
fn code_only(rel: &str) -> String {
    read_src(rel)
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The C7 files (judge.rs and unit_tests.rs excluded, see module doc) build no
/// `Decision` themselves.
#[test]
fn c7_files_build_no_decisions() {
    let files = [
        "src/detect/interpreter.rs",
        "src/detect/interpreter/code_building.rs",
        "src/detect/interpreter/comments.rs",
        "src/detect/interpreter/inert_literal.rs",
        "src/detect/interpreter/invocation.rs",
        "src/detect/interpreter/open_mode.rs",
        "src/detect/interpreter/osascript.rs",
        "src/detect/interpreter/python_escape.rs",
        "src/detect/interpreter/python_file.rs",
        "src/detect/interpreter/python_literal_target.rs",
        "src/detect/interpreter/python_semantics.rs",
        "src/detect/interpreter/python_semantics/method_refs.rs",
        "src/detect/interpreter/python_semantics/values.rs",
        "src/detect/interpreter/python_written_files.rs",
        "src/detect/interpreter/shell_calls.rs",
    ];
    let needles = [
        "Decision::deny(",
        "Decision::ask(",
        "Decision::deny_system_harm(",
        "recommend_against(",
        "Decision::Deny(format!",
        "Decision::Ask(format!",
    ];
    let mut left = Vec::new();
    for f in files {
        let body = code_only(f);
        for n in needles {
            for (i, l) in body.lines().enumerate() {
                if l.contains(n) {
                    left.push(format!("{f}: `{n}` (code line {})", i + 1));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "legacy C7 Decision builders remain: {left:#?}"
    );
}

/// The legacy reason texts are gone from the code (they live in the rules).
#[test]
fn legacy_reason_text_removed() {
    let cases: &[(&str, &[&str])] = &[
        (
            "src/detect/interpreter/python_semantics/values.rs",
            &[
                "cannot resolve statically",
                "listing the top of the working tree",
                "which holds protected gate/config paths",
                "which does what `{line}` does",
            ],
        ),
        (
            "src/detect/interpreter/python_semantics/method_refs.rs",
            &["other than by calling it directly"],
        ),
    ];
    let mut left = Vec::new();
    for (f, needles) in cases {
        let body = code_only(f);
        let flat = body.replace("\\\n", "").replace("  ", " ");
        for n in *needles {
            if flat.contains(n) || body.contains(n) {
                left.push(format!("{f} still contains {n:?}"));
            }
        }
    }
    assert!(left.is_empty(), "legacy C7 reason text remains: {left:#?}");
}
