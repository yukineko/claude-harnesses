#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-c12-analysis-limit, 2026-12-04): catalog family C12 AnalysisLimit
//! (docs/specs/blastguard-family-catalog.md row C12: "解析不能・予算超過の Ask,
//! 予算尽きの Deny `budget.rs:238` を含む") must be decided by declarative rules
//! (`rules/analysis_limit.toml`), not by hand-written `Decision` builders.
//!
//! Inventory (grep `Decision::ask(` / `Decision::deny(` /
//! `Decision::deny_system_harm(` / `recommend_against(` / `Decision::{Deny,Ask}(`
//! constructors, unit_tests / tests.rs excluded) at main 35ff22dd6. 26 builders
//! in 8 files; the catalog's "約 28" also counts the `ほか` that this grep did not
//! find, so the two numbers are NOT reconciled (see NOT CLAIMED):
//!
//! - `src/detect.rs` (6): 663 command word from a run-time value ("the command
//!   executed here comes from `{word}`, whose value only exists at run time");
//!   1341 loop variable takes more than MAX_LOOP_VARIANTS combinations ("takes
//!   {count} combinations of values here, more than blastguard evaluates");
//!   1740 earlier cd/pushd moved the directory and the segment's relative
//!   operands were never resolved ("resolves to `{program}`, but an earlier
//!   `cd`/`pushd` ..."); 1778 command word is an expansion
//!   (`EXPANSION_HEAD_TAIL`); 1913 / 1919 unknown head whose tail is a destructive
//!   line / itself unknown ("is not a command blastguard recognises, and ...").
//! - `src/detect/command_at.rs` (2): 125 eval/-c text lost its line breaks;
//!   134 non-POSIX shell language ("runs code in a non-POSIX shell language").
//! - `src/detect/readings.rs` (8): 274 the config-alias Ask (reason built in
//!   `readings/git_line_words.rs`: "an earlier statement of this line changes
//!   git's config"); 338 unquoted here-document body expansion; 355 / 446 / 480
//!   `LINE_CONTINUATION_UNDETERMINED`; 378 / 455 `FUNCTION_CALL_UNDETERMINED`;
//!   417 bash 3.2 here-doc inside `$(...)`.
//! - `src/detect/budget.rs` (5): 226 / 233 / 255 the budget Ask `why`
//!   (`TOO_COMPLEX`, "command is too complex to analyse within the safety
//!   budget"); 238 the budget-exhausted system-harm Deny (`deny_system_harm`:
//!   "{why} — and the text may reach a system directory ..."); 299
//!   `depth_exhausted` ("command nests shell/wrapper invocations deeper than ...").
//! - `src/detect/cwd.rs` (2): 378 quoted/escaped operand after a `cd`; 392
//!   relative operand after a `cd`/`pushd` whose target is unresolved.
//! - `src/detect/brace_words.rs` (1): 153 `too_many_ask` ("brace-expands into
//!   more words than blastguard will enumerate").
//!
//! EXCLUDED as other families (by reason text, not line):
//! - `detect.rs` `recommend_against(redirect_call::judge(..))` (family C8, already
//!   migrated; `words.rs` `recommend_against` itself is a text suffix helper);
//! - `detect/backtick_text.rs` ("a backtick inside a double-quoted argument" —
//!   a message-content rule, not an analysis limit);
//! - `detect/heredoc_data.rs` ("the lines after a Python program fed on stdin
//!   could not be judged apart", C6/C7 stdin-program shape) and
//!   `detect/option_words.rs` (`Decision::ask(why)` where `why` comes from
//!   `dequoted_redirect_word`, C8): both look like analysis limits but their
//!   reason text is owned by another family's code, so they are NOT pinned here
//!   (UNVERIFIED, left for the implementer / a later row);
//! - `interpreter/judge.rs` fallback, `verdict_acc.rs`, `model.rs`, `main.rs`.
//!
//! FIXED NAMES (the implementer must use exactly these): `Family::AnalysisLimit`
//! listed in `MIGRATED_FAMILIES`; rules in `rules/analysis_limit.toml`, every rule
//! `tool = "analysis_limit"`; rule ids and decisions in `RULES` below; reason
//! texts byte-identical to today's apart from the placeholders
//! `{analysis.word}`, `{analysis.name}`, `{analysis.count}`, `{analysis.limit}`,
//! `{analysis.head}`, `{analysis.program}`, `{analysis.cmd}`,
//! `{analysis.detail}`, `{analysis.operand}`, `{analysis.sub}`,
//! `{analysis.config}`. The visit-counter feed API (catalog C12 note) is the
//! implementer's design and is NOT pinned (no name is known to me).
//! The Deny rule's reason ends with the system-harm mark
//! (`src/model.rs` `SYSTEM_HARM_MARK`), as in `rules/interpreter.toml`.
//!
//! The fail-closed fallback for "no rule decided / Undetermined" (like
//! `interpreter/judge.rs`) may build a `Decision`, but must live OUTSIDE the
//! files scanned in `c12_files_build_no_decisions`.
//!
//! NOT CLAIMED: constants `UNKNOWN_VERB_ASK` / `EXPANSION_HEAD_TAIL` are matched
//! by text elsewhere (`shell_calls.rs`, `interpreter.rs`, `detect.rs`), so their
//! text is not required to disappear; only the builders are. No engine-only rows
//! (the fact names are the implementer's design). Behaviour rows below are
//! GREEN today and must stay GREEN (verdict class parity); they prove nothing
//! about rule ids.

use blastguard::detect::detect;
use blastguard::model::Decision;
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

struct Rule {
    id: &'static str,
    decision: &'static str,
    fragments: &'static [&'static str],
    placeholders: &'static [&'static str],
}

const HARM_MARK: &str = "[system harm: refused on every request, never handed back as a question]";

const TOO_COMPLEX: &str = "command is too complex to analyse within the safety budget — \
blastguard cannot vouch for it either way";

const RULES: &[Rule] = &[
    Rule {
        id: "analysis-limit-command-word-unresolvable",
        decision: "ask",
        fragments: &[
            "the command executed here comes from `",
            "`, whose value only exists at run time — blastguard cannot see what would actually run",
        ],
        placeholders: &["{analysis.word}"],
    },
    Rule {
        id: "analysis-limit-loop-variants-too-many",
        decision: "ask",
        fragments: &[
            "the loop variable `$",
            "` takes ",
            " combinations of values here, more than blastguard evaluates (",
            ") — it cannot tell what path this command reaches through it, and refuses to guess",
        ],
        placeholders: &["{analysis.name}", "{analysis.count}", "{analysis.limit}"],
    },
    Rule {
        id: "analysis-limit-cd-rewrite-lost",
        decision: "ask",
        fragments: &[
            "the command word `",
            "` resolves to `",
            "`, but an earlier `cd`/`pushd` on this line moved the working directory and this \
segment's relative operands were never resolved against it",
        ],
        placeholders: &["{analysis.head}", "{analysis.program}"],
    },
    Rule {
        id: "analysis-limit-command-word-expansion",
        decision: "ask",
        fragments: &[
            "the command word `",
            "` is an expansion whose value only exists at run time — blastguard cannot tell \
what program this runs",
        ],
        placeholders: &["{analysis.head}"],
    },
    Rule {
        id: "analysis-limit-unknown-head-destructive-tail",
        decision: "ask",
        fragments: &[
            "` is not a command blastguard recognises, and what follows it parses as a \
destructive command line — blastguard cannot tell whether `",
            "` runs it",
        ],
        placeholders: &["{analysis.head}"],
    },
    Rule {
        id: "analysis-limit-unknown-head-unknown-tail",
        decision: "ask",
        fragments: &[
            "` is not a command blastguard recognises, and neither is what follows it — ",
        ],
        placeholders: &["{analysis.head}", "{analysis.detail}"],
    },
    Rule {
        id: "analysis-limit-eval-line-breaks-lost",
        decision: "ask",
        fragments: &[
            "`'s command string could not be read with its line breaks intact",
        ],
        placeholders: &["{analysis.cmd}"],
    },
    Rule {
        id: "analysis-limit-non-posix-shell",
        decision: "ask",
        fragments: &[
            "` runs code in a non-POSIX shell language that blastguard cannot analyse — it \
cannot tell what this would do, so it refuses to guess",
        ],
        placeholders: &["{analysis.cmd}"],
    },
    Rule {
        id: "analysis-limit-too-complex",
        decision: "ask",
        fragments: &[TOO_COMPLEX],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-too-complex-system-harm",
        decision: "deny",
        fragments: &[
            TOO_COMPLEX,
            " — and the text may reach a system directory or has a part blastguard cannot \
determine, so it is refused",
            HARM_MARK,
        ],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-depth-exhausted",
        decision: "ask",
        fragments: &[
            "command nests shell/wrapper invocations deeper than blastguard analyses (recursion \
depth limit) — analysis did not finish, so blastguard cannot vouch for it either way",
        ],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-cwd-quoted-operand",
        decision: "ask",
        fragments: &[
            "` names the quoted / escaped operand `",
            "` after a `cd` — blastguard could not remove its quoting to one literal word, so \
it cannot tell whether that operand is an option, an absolute path or a path inside the \
directory the `cd` entered, and refuses to guess",
        ],
        placeholders: &["{analysis.head}", "{analysis.operand}"],
    },
    Rule {
        id: "analysis-limit-cwd-unknown-relative",
        decision: "ask",
        fragments: &[
            "` operates on a RELATIVE path after an earlier cd/pushd whose target directory \
blastguard could not statically resolve — it cannot tell whether this reaches a protected \
gate/config path, and refuses to guess",
        ],
        placeholders: &["{analysis.head}"],
    },
    Rule {
        id: "analysis-limit-heredoc-expansion-undetermined",
        decision: "ask",
        fragments: &[
            "the body of an unquoted here-document (`<<EOF`) is expanded by the shell — its \
`$(...)` and backtick spans run as commands — and blastguard cannot determine how this one \
expands, so it cannot vouch for it either way",
        ],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-line-continuation-undetermined",
        decision: "ask",
        fragments: &[
            "the shell removes a backslash-newline (line continuation) before it reads the \
words, and blastguard cannot determine how this command reads with them removed (a \
here-document whose lines it joins, or nesting too deep) — it cannot vouch for it either way",
        ],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-function-call-undetermined",
        decision: "ask",
        fragments: &[
            "a shell function defined on this line is called, and bash runs its body with the \
variables in effect at the CALL — blastguard cannot determine what that body does at the call \
(an unmodelled definition shape, recursion, or a layout it cannot read), so it cannot vouch \
for it either way",
        ],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-bash32-heredoc-subst",
        decision: "ask",
        fragments: &[
            "macOS /bin/bash 3.2 and /bin/sh read a here-document inside `$(...)` as command \
text (a `)` in its body can end the substitution early and run what follows), and blastguard \
cannot determine how bash 3.2 parses this one — it cannot vouch for it either way",
        ],
        placeholders: &[],
    },
    Rule {
        id: "analysis-limit-git-config-alias",
        decision: "ask",
        fragments: &[
            "an earlier statement of this line changes git's config (",
            "), and `git ",
            "` could be an alias it defines: blastguard cannot establish what runs, so it \
refuses to guess",
        ],
        placeholders: &["{analysis.config}", "{analysis.sub}"],
    },
    Rule {
        id: "analysis-limit-brace-expansion-too-many",
        decision: "ask",
        fragments: &[
            "this command line brace-expands into more words than blastguard will enumerate, \
so what the shell runs is not established — it refuses to guess",
        ],
        placeholders: &[],
    },
];

/// `Family::AnalysisLimit` is listed (Debug text, so this compiles before the
/// variant exists).
#[test]
fn analysis_limit_family_is_migrated() {
    let fams = format!("{:?}", blastguard::ruleengine::MIGRATED_FAMILIES);
    assert!(
        fams.contains("AnalysisLimit"),
        "Family::AnalysisLimit is not in MIGRATED_FAMILIES: {fams}"
    );
}

#[test]
fn analysis_limit_rules_file_exists_with_tool() {
    let f = crate_path("rules/analysis_limit.toml");
    assert!(f.is_file(), "rules/analysis_limit.toml does not exist");
    let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
    assert!(
        text.contains("tool = \"analysis_limit\""),
        "rules/analysis_limit.toml has no `tool = \"analysis_limit\"` match"
    );
}

/// Every fixed id exists in `rules/analysis_limit.toml` with the right
/// decision, tool, byte-identical reason fragments (in order) and placeholders;
/// exactly the budget-exhausted rule is a Deny.
#[test]
fn every_analysis_limit_rule_defined_with_decision_and_reason() {
    let f = crate_path("rules/analysis_limit.toml");
    let own = fs::read_to_string(&f).unwrap_or_default();
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for r in RULES {
        let Some(blk) = block_of(&toml, r.id) else {
            bad.push(format!("{}: not defined in rules/*.toml", r.id));
            continue;
        };
        if block_of(&own, r.id).is_none() {
            bad.push(format!(
                "{}: not defined in rules/analysis_limit.toml",
                r.id
            ));
        }
        if field_of(&toml, r.id, "decision").as_deref() != Some(r.decision) {
            bad.push(format!(
                "{}: decision {:?}, want {:?}",
                r.id,
                field_of(&toml, r.id, "decision"),
                r.decision
            ));
        }
        if !blk.iter().any(|l| l.trim() == "tool = \"analysis_limit\"") {
            bad.push(format!("{}: missing tool = \"analysis_limit\"", r.id));
        }
        let Some(reason) = field_of(&toml, r.id, "reason") else {
            bad.push(format!("{}: no single-line reason", r.id));
            continue;
        };
        let mut from = 0usize;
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
    assert!(bad.is_empty(), "analysis-limit rules wrong: {bad:#?}");
}

/// The files holding C12 sites build no `Decision` themselves any more. Each of
/// these files only had C12 builders (the other-family hits are excluded in the
/// module doc and live in other files).
#[test]
fn c12_files_build_no_decisions() {
    let files = [
        "src/detect.rs",
        "src/detect/command_at.rs",
        "src/detect/readings.rs",
        "src/detect/budget.rs",
        "src/detect/cwd.rs",
        "src/detect/brace_words.rs",
    ];
    let pats = [
        "Decision::ask(",
        "Decision::deny(",
        "Decision::deny_system_harm(",
        "Decision::Ask(format!",
        "Decision::Deny(format!",
        "Decision::Ask(\"",
        "Decision::Deny(\"",
    ];
    let mut left = Vec::new();
    for f in files {
        let body = code_only(f);
        for (n, line) in body.lines().enumerate() {
            for p in pats {
                if line.contains(p) {
                    left.push(format!(
                        "{f}: builder `{p}` at code line {}: {}",
                        n + 1,
                        line.trim()
                    ));
                }
            }
        }
    }
    assert!(
        left.is_empty(),
        "C12 files still build Decisions: {left:#?}"
    );
}

/// The legacy reason strings are gone from the code (they live in the rules).
#[test]
fn legacy_c12_reason_text_removed() {
    let cases: &[(&str, &[&str])] = &[
        (
            "src/detect.rs",
            &[
                "whose value only exists at run time — blastguard cannot see",
                "combinations of values here",
                "resolves to `{program}`, but an earlier",
                "and what follows it parses as a destructive command line",
                "and neither is what follows it",
            ],
        ),
        (
            "src/detect/command_at.rs",
            &[
                "could not be read with its line breaks intact",
                "non-POSIX shell language",
            ],
        ),
        (
            "src/detect/readings.rs",
            &[
                "is expanded by the shell",
                "macOS /bin/bash 3.2 and /bin/sh read",
                "the shell removes a backslash-newline",
            ],
        ),
        (
            "src/detect/function_calls.rs",
            &["a shell function defined on this line is called"],
        ),
        (
            "src/detect/readings/git_line_words.rs",
            &["could be an alias it defines"],
        ),
        (
            "src/detect/budget.rs",
            &[
                "too complex to analyse within the safety budget",
                "may reach a system directory or has a part",
                "deeper than blastguard analyses",
            ],
        ),
        (
            "src/detect/cwd.rs",
            &[
                "names the quoted / escaped operand",
                "operates on a RELATIVE path after an earlier cd/pushd",
            ],
        ),
        (
            "src/detect/brace_words.rs",
            &["brace-expands into more words than blastguard will enumerate"],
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
    assert!(left.is_empty(), "legacy C12 reason text remains: {left:#?}");
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum V {
    Ask,
    Deny,
    Allow,
}

fn class(d: &Decision) -> V {
    match d {
        Decision::Allow => V::Allow,
        Decision::Ask(_) => V::Ask,
        _ => V::Deny,
    }
}

/// Verdict-class parity rows measured on main (see the probe note in the final
/// report): GREEN today, must stay GREEN through the migration.
#[test]
fn behaviour_rows_keep_their_verdict_class() {
    let rows: Vec<(String, V)> = behaviour_rows();
    let mut bad = Vec::new();
    for (cmd, want) in rows {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        if class(&d) != want {
            bad.push(format!("{cmd:?}: got {d:?}, want {want:?}"));
        }
    }
    assert!(bad.is_empty(), "verdict class changed: {bad:#?}");
}

fn behaviour_rows() -> Vec<(String, V)> {
    let mut nest = String::from("echo hi");
    for _ in 0..12 {
        nest = format!("bash -c '{}'", nest.replace('\'', "'\\''"));
    }
    let mut big = String::new();
    for v in ["a", "b", "c"] {
        big.push_str(&format!(
            "for {v} in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do "
        ));
    }
    big.push_str("rm $a$b$c; done; done; done");
    vec![
        ("$FOO x".to_string(), V::Ask),
        // re-anchored: 14dbb422 size-weighted budget; Ask->Deny is restrictive, ruling 2026-12-04 Ask eradication
        // re-anchored 2026-12-11 (docs/specs/blastguard-policy.md section 0: a line is never Deny for
        // its length alone): 12 nested `bash -c '...echo hi...'` is over the parse cap, but it spells
        // no system word, no expansion and no quote-split system path, so the hook's final verdict
        // is Allow (observed with the hook binary on this exact command). `detect` itself still
        // returns the depth-limit Ask that `mission::apply` resolves, so this row pins Ask.
        (nest, V::Ask),
        ("fish -c 'echo hi'".to_string(), V::Ask),
        (big, V::Ask),
        (
            "rm {a,b,c,d,e,f,g,h}{a,b,c,d,e,f,g,h}{a,b,c,d,e,f,g,h}{a,b,c,d,e,f,g,h}{a,b,c,d,e,f,g,h}"
                .to_string(),
            // re-anchored: unquoted brace expansion is a pipeline Deny (ruling 2026-12-08
            // "brace expansion Deny"), not the old Ask-on-limit.
            V::Deny,
        ),
        ("f() { f; }; f".to_string(), V::Ask),
        ("cd /tmp && rm 'a\\ b'".to_string(), V::Ask),
        ("cd $(mktemp -d) && rm x.txt".to_string(), V::Ask),
    ]
}
