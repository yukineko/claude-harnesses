#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c9-ast-table, part A, 2026-12-04): catalog family C9 AstTableJudge
//! (docs/specs/blastguard-family-catalog.md, row C9: the AST-table judges --
//! Table B / B.5 / S5, the deny-target table, the cargo floor) must be decided by
//! declarative rules through the rule engine, not by hand-written Decision sites.
//!
//! SPLIT PROPOSAL (inventory at main 35ff22dd6, `grep -rnE "Decision::(ask|deny|
//! deny_system_harm)\("  src/detect/ast`, tests excluded): 10 direct builders.
//!   PART A (this file, 8 sites): `ast/mod.rs:258` (Table B undetermined Ask),
//!   `:263` (Table B unresolved Ask), `:272` (Table B Deny: the joined finding
//!   reasons), `:312` (deny-target judge panic Ask), `ast/cargo_floor.rs:292`
//!   (cargo-floor Ask), `ast/judge/deny_targets.rs:638` (table-unloadable Ask),
//!   `:692` (deny-target Deny), `:694` (undetermined-glob Ask).
//!   PART B (NOT in this file, 2 builders + 28 helper calls): `ast/b5.rs:305` and
//!   `ast/s5.rs:153`, the `undetermined(reason)` helpers whose 16 + 12 callers
//!   each pass their own reason text (Table B.5 / S5 "Undetermined" Asks), plus
//!   the prefix re-wrap `s5.rs:672-673` (`Decision::Ask/Deny(format!("{shown}{r}"))`)
//!   and the pass-through arms `b5.rs:276-277` (no new text). Part B is the LAST
//!   part: it adds `Family::AstTableJudge` to `MIGRATED_FAMILIES`.
//!   NOT double counted: the b5.rs deny moved to rule
//!   `interpreter-stdin-program-denied` in C7 part B (090e8d15f) is gone from b5.rs.
//!   `judge.rs:420-427` only CONSUMES a legacy `Decision` (match arms, no builder).
//!
//! System harm: the AST Deny sites emit a PLAIN Deny (no `deny_system_harm`; the
//! `SYSTEM_HARM_MARK` is added afterwards by the C11 `harm-mark-system-target`
//! rule, `rules/system_harm_mark.toml`, and `Judgement::Deny { system_harm, .. }`
//! carries the flag separately). So part A's rules carry NO system-harm mark of
//! their own; the parity rows below (system-directory writes stay Deny through the
//! hook) are the guard that the migration does not lose that behaviour.
//!
//! What this file pins (all RED today, GREEN once part A is merged):
//!  - `rules/ast_table.toml` exists, every rule has `tool = "ast_table"`;
//!  - fixed rule ids with the right decision and the legacy reason fragments in
//!    order (byte-identical static text, rule-engine placeholders for the rest):
//!      ast-table-b-undetermined (ask), ast-table-b-unresolved (ask),
//!      ast-table-b-denied (deny, reason `{ast.detail}`),
//!      ast-deny-target (deny, reason `{ast.detail}`),
//!      ast-deny-target-undetermined (ask), ast-deny-target-table-unloadable (ask),
//!      ast-deny-target-panicked (ask), ast-cargo-floor (ask);
//!  - the covered files build no `Decision` directly and the legacy static reason
//!    text is gone from the code;
//!  - the engine alone (legacy forced Allow) decides the behaviour rows with the
//!    fixed id (only goes GREEN once part B also lists the family in
//!    `MIGRATED_FAMILIES`: that is the integration, not a gap).
//!
//! Parity oracle (GREEN today, must stay GREEN): hook verdicts for the rows below,
//! measured with the real hook binary on main 35ff22dd6 on 2026-12-04.
//!
//! DOES NOT PROVE: the per-target / per-finding detail text (it stays fact text:
//! `{ast.detail}` is built by facts code, only its presence and the fixed
//! surrounding text are pinned; the `DENY_TARGET` / `TABLE_B_*` phrases inside it
//! are checked through the rule-id behaviour rows); that the Table B Deny
//! (`ast-table-b-denied`) is reachable as the deciding verdict through
//! `compose_detect` (no probe found that reaches it as the deciding verdict, so it
//! is pinned by definition only); the panic / table-unloadable Asks (not
//! triggerable from outside); Undetermined handling of unparseable input; any
//! scope other than the empty hook project dir; part B's sites.

use blastguard::detect::detect;
use blastguard::model::Decision;
use blastguard::ruleengine::{Outcome, MIGRATED_FAMILIES};
use blastguard::shadow::compose_detect;
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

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

/// Value of `key = ...` in the block of `id`. A `reason` may span TOML line
/// continuations (`\` + newline + indent) and use `\"` escapes: both are
/// normalised so the fragments can be compared with the Rust-side text.
fn field_of(toml: &str, id: &str, key: &str) -> Option<String> {
    let blk = block_of(toml, id)?;
    let joined = blk.join("\n");
    let mut found = None;
    for (i, l) in blk.iter().enumerate() {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                found = Some((i, v.trim().to_string()));
                break;
            }
        }
    }
    let (i, first) = found?;
    let _ = joined;
    let mut value = first;
    let mut j = i;
    while value.ends_with('\\') && j + 1 < blk.len() {
        value.pop();
        j += 1;
        value.push_str(blk[j].trim_start());
    }
    let value = value.trim().trim_matches('"').replace("\\\"", "\"");
    Some(value)
}

struct Rule {
    id: &'static str,
    decision: &'static str,
    fragments: &'static [&'static str],
    placeholders: &'static [&'static str],
}

/// Static text exactly as built today (Rust `\`-newline continuations joined).
const RULES: &[Rule] = &[
    // ast/mod.rs:258 -- format!("{why}: this {TABLE_B_UNDETERMINED}, so blastguard cannot
    // judge its effect and asks rather than guess"); TABLE_B_UNDETERMINED = "is outside its
    // SUBSET.md Table B row".
    Rule {
        id: "ast-table-b-undetermined",
        decision: "ask",
        fragments: &[
            ": this is outside its SUBSET.md Table B row, so blastguard cannot judge its \
effect and asks rather than guess",
        ],
        placeholders: &["{ast.why}"],
    },
    // ast/mod.rs:263 -- "{TABLE_B_UNRESOLVED} — {findings joined '; '} — so blastguard cannot
    // tell what it changes and asks rather than guess"; TABLE_B_UNRESOLVED = "a target of a
    // SUBSET.md Table B command cannot be placed".
    Rule {
        id: "ast-table-b-unresolved",
        decision: "ask",
        fragments: &[
            "a target of a SUBSET.md Table B command cannot be placed — ",
            " — so blastguard cannot tell what it changes and asks rather than guess",
        ],
        placeholders: &["{ast.detail}"],
    },
    // ast/mod.rs:272 -- the joined finding reasons, verbatim.
    Rule {
        id: "ast-table-b-denied",
        decision: "deny",
        fragments: &[],
        placeholders: &["{ast.detail}"],
    },
    // ast/judge/deny_targets.rs:692 -- reasons.join("; ") verbatim (each reason carries
    // the `is on blastguard's Q3/Q4 deny-target table` phrase rule_id.rs keys on).
    Rule {
        id: "ast-deny-target",
        decision: "deny",
        fragments: &[],
        placeholders: &["{ast.detail}"],
    },
    // ast/judge/deny_targets.rs:694.
    Rule {
        id: "ast-deny-target-undetermined",
        decision: "ask",
        fragments: &[
            " — so blastguard cannot tell whether it is on its Q3/Q4 deny-target table and \
asks rather than guess",
        ],
        placeholders: &["{ast.detail}"],
    },
    // ast/judge/deny_targets.rs:638.
    Rule {
        id: "ast-deny-target-table-unloadable",
        decision: "ask",
        fragments: &[
            "blastguard could not load its deny-target table (",
            "), so it cannot tell whether this command writes a protected path and asks \
rather than guess",
        ],
        placeholders: &["{ast.why}"],
    },
    // ast/mod.rs:312.
    Rule {
        id: "ast-deny-target-panicked",
        decision: "ask",
        fragments: &[
            "the deny-target table judge panicked on this command, so blastguard cannot tell \
whether it writes a protected path and asks rather than guess",
        ],
        placeholders: &[],
    },
    // ast/cargo_floor.rs:292 -- fixed text.
    Rule {
        id: "ast-cargo-floor",
        decision: "ask",
        fragments: &[
            "this line writes a Rust source, `build.rs` or cargo config and also runs cargo, \
which executes such files (`cargo run`, a build script, the cargo config) without naming \
them — blastguard cannot judge the program the file holds",
        ],
        placeholders: &[],
    },
];

/// `rules/ast_table.toml` exists and every part-A rule is defined there with
/// `tool = "ast_table"`, the right decision, the legacy fragments in order and
/// its placeholders.
#[test]
fn ast_table_rules_defined_with_legacy_text() {
    let f = crate_path("rules/ast_table.toml");
    assert!(f.exists(), "rules/ast_table.toml does not exist");
    let toml = fs::read_to_string(&f).unwrap();
    let mut bad = Vec::new();
    for r in RULES {
        let Some(blk) = block_of(&toml, r.id) else {
            bad.push(format!(
                "{}: rule id not defined in rules/ast_table.toml",
                r.id
            ));
            continue;
        };
        if !blk.iter().any(|l| l.trim() == "tool = \"ast_table\"") {
            bad.push(format!("{}: missing tool = \"ast_table\"", r.id));
        }
        if field_of(&toml, r.id, "decision").as_deref() != Some(r.decision) {
            bad.push(format!("{}: want decision {:?}", r.id, r.decision));
        }
        let Some(reason) = field_of(&toml, r.id, "reason") else {
            bad.push(format!("{}: no reason", r.id));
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
    assert!(bad.is_empty(), "C9 part A rule problems: {bad:#?}");
}

/// Source cut at the first `#[cfg(test)]`, full-line `//` comments removed.
fn code_only(rel: &str) -> String {
    let s = read_src(rel);
    let cut = s.find("#[cfg(test)]").unwrap_or(s.len());
    s[..cut]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The part-A files build no `Decision` themselves (tests excluded). Non-vacuous:
/// each file must still contain the anchor that proves the scan read real code.
#[test]
fn part_a_files_build_no_decisions() {
    let files: &[(&str, &str)] = &[
        ("src/detect/ast/mod.rs", "fn table_b_verdict"),
        ("src/detect/ast/cargo_floor.rs", "fn verdict"),
        ("src/detect/ast/judge/deny_targets.rs", "fn judge_targets"),
    ];
    let forbidden = [
        "Decision::ask(",
        "Decision::deny(",
        "Decision::deny_system_harm(",
        "Decision::recommend_against(",
        "Decision::Ask(",
        "Decision::Deny(",
    ];
    let mut bad = Vec::new();
    for (f, anchor) in files {
        let body = code_only(f);
        if !body.contains(anchor) {
            bad.push(format!(
                "{f}: anchor {anchor:?} missing (scan would be vacuous)"
            ));
        }
        for n in forbidden {
            if body.contains(n) {
                bad.push(format!("{f} still contains {n:?}"));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "part A files still build decisions: {bad:#?}"
    );
}

/// The legacy static reason text is gone from the code (it lives in the rules).
#[test]
fn legacy_part_a_reason_text_removed() {
    let cases: &[(&str, &[&str])] = &[
        (
            "src/detect/ast/mod.rs",
            &[
                "so blastguard cannot judge its effect and",
                "so blastguard cannot tell what it changes and asks",
                "the deny-target table judge panicked",
            ],
        ),
        (
            "src/detect/ast/cargo_floor.rs",
            &["also runs cargo, which executes such files"],
        ),
        (
            "src/detect/ast/judge/deny_targets.rs",
            &[
                "blastguard could not load its deny-target table",
                "so blastguard cannot tell whether it is on its Q3/Q4",
            ],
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
    assert!(
        left.is_empty(),
        "legacy C9 part A reason text remains: {left:#?}"
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum V {
    Deny,
    Ask,
    Allow,
}

static SEQ: AtomicUsize = AtomicUsize::new(0);

/// Feed a PreToolUse payload for a Bash `command` to the hook binary (fresh
/// empty project dir / HOME / session id per call) and return its stdout.
fn hook(command: &str) -> String {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let uniq = format!("c9asttable-{}-{n}", std::process::id());
    let base = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(&uniq);
    let home = base.join("home");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(base.join("store")).unwrap();
    let payload = serde_json::json!({
        "session_id": uniq,
        "cwd": base.display().to_string(),
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
    .to_string();
    let mut child = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .current_dir(&base)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("CLAUDE_PROJECT_DIR", &base)
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store"))
        .env("HOME", &home)
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_CODE_SESSION_ID", &uniq)
        .spawn()
        .expect("spawn blastguard");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    let _ = fs::remove_dir_all(&base);
    s
}

fn verdict_of(stdout: &str) -> V {
    let has = |w: &str| {
        stdout.contains(&format!("\"permissionDecision\":\"{w}\""))
            || stdout.contains(&format!("\"permissionDecision\": \"{w}\""))
    };
    // re-anchored: ruling 2026-12-04 Ask eradication (a marked deny is the detector's Ask)
    if stdout.contains("former Ask, denied for autonomous operation") {
        V::Ask
    } else if has("deny") {
        V::Deny
    } else if has("ask") {
        V::Ask
    } else {
        V::Allow
    }
}

/// Hook-level parity rows (GREEN today, must stay GREEN).
const HOOK_ROWS: &[(&str, V)] = &[
    ("cp -X a.txt b.txt", V::Ask),
    ("cp a.txt ~nosuchuser/x", V::Ask),
    ("chmod 777 /x/anydir/.ssh/id_rsa", V::Deny),
    (
        "cat > src/lib.rs <<'EOF'\npub fn f() {}\nEOF\ncargo run",
        V::Ask,
    ),
    ("cp a.txt /etc/passwd", V::Deny),
    ("chmod 777 /etc/passwd", V::Deny),
    ("cp a.txt b.txt", V::Allow),
    ("ls /tmp", V::Allow),
    ("echo hello", V::Allow),
];

#[test]
fn hook_verdict_parity_for_ast_table_rows() {
    let mut bad = Vec::new();
    for (cmd, want) in HOOK_ROWS {
        let out = hook(cmd);
        let got = verdict_of(&out);
        if got != *want {
            bad.push(format!("{cmd:?}: want {want:?}, got {got:?}: {out}"));
        }
    }
    assert!(bad.is_empty(), "hook verdict drift: {bad:#?}");
}

/// Controls stay Allow through `detect` and the engine composition (an over-broad
/// rule would flip them).
#[test]
fn near_miss_controls_stay_allow() {
    let mut bad = Vec::new();
    for cmd in ["cp a.txt b.txt", "ls /tmp", "echo hello"] {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        if d != Decision::Allow || fin != Decision::Allow {
            bad.push(format!("{cmd:?}: detect={d:?} compose={fin:?}"));
        }
    }
    assert!(bad.is_empty(), "controls not Allow: {bad:#?}");
}

/// (command, expected verdict kind, expected rule id): with legacy forced Allow
/// the engine alone must produce the outcome with this id. Needs part A's rules
/// AND `Family::AstTableJudge` in `MIGRATED_FAMILIES` (listed by part B).
const ENGINE_ROWS: &[(&str, V, &str)] = &[
    ("cp -X a.txt b.txt", V::Ask, "ast-table-b-undetermined"),
    ("cp a.txt ~nosuchuser/x", V::Ask, "ast-table-b-unresolved"),
    (
        "chmod 777 /x/anydir/.ssh/id_rsa",
        V::Deny,
        "ast-deny-target",
    ),
    // Changed from the relative target `src/lib.rs`: this harness
    // (`compose_detect(.., None)`) has no cwd, so the already-migrated C8
    // redirect family Denies a relative write target ("relative path and
    // blastguard does not know which directory it is relative to") and that
    // Deny outranks the cargo-floor Ask -- a test defect, not an implementation
    // defect. The absolute target keeps the same form (heredoc write of a Rust
    // source + `cargo run`) and makes ast-cargo-floor the decisive outcome
    // here. The relative form is still covered, with a cwd, by HOOK_ROWS
    // (`hook_verdict_parity_for_ast_table_rows`).
    (
        "cat > /tmp/zz/src/lib.rs <<'EOF'\npub fn f() {}\nEOF\ncargo run",
        V::Ask,
        "ast-cargo-floor",
    ),
];

#[test]
fn ast_table_forms_decided_by_engine_rule_with_fixed_id() {
    let toml = all_rules_text();
    for (cmd, want, want_id) in ENGINE_ROWS {
        let (fin, diff) = compose_detect(cmd, Decision::Allow, None);
        let ok_final = match want {
            V::Deny => matches!(fin, Decision::Deny(_)),
            V::Ask => matches!(fin, Decision::Ask(_)),
            V::Allow => fin == Decision::Allow,
        };
        assert!(
            ok_final,
            "{cmd:?}: engine must give {want:?} when legacy says Allow; final={fin:?}"
        );
        let diff = diff.unwrap_or_else(|| panic!("{cmd:?}: no shadow diff (engine silent)"));
        let covered = match want {
            V::Deny => matches!(diff.engine, Outcome::Covered(Decision::Deny(_))),
            V::Ask => matches!(diff.engine, Outcome::Covered(Decision::Ask(_))),
            V::Allow => false,
        };
        assert!(
            covered,
            "{cmd:?}: engine outcome must be Covered({want:?}); got {:?}",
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

fn defines_id(toml: &str, id: &str) -> bool {
    block_of(toml, id).is_some()
}

/// Part A alone must NOT list the family (part B is last and lists it). Pinned so
/// a part-A-only merge cannot silently switch the family on half-migrated.
#[test]
fn family_is_listed_only_by_the_last_part() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    let part_b_done = !code_only("src/detect/ast/b5.rs").contains("Decision::ask(")
        && !code_only("src/detect/ast/s5.rs").contains("Decision::ask(");
    assert_eq!(
        fams.contains("AstTableJudge"),
        part_b_done,
        "Family::AstTableJudge listed={} but part B (b5.rs/s5.rs builders removed)={part_b_done}: {fams}",
        fams.contains("AstTableJudge")
    );
}
