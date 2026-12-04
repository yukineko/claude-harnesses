#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! RED (mig-c4-pipeline-overlay, 2026-12-04): catalog family C4 PipelineOverlay
//! (docs/specs/blastguard-family-catalog.md row C4: "最終判定への後付け（payload
//! 不可読 Ask、内部エラー Deny、subagent/flow の Ask→Deny、2 度目の同一要求、
//! ask-rules、承認記憶）") must be decided by declarative rules
//! (`rules/pipeline_overlay.toml`), not by hand-written `Decision` builders in
//! `src/main.rs`.
//!
//! Author: test author, NOT the implementer. Written against main 9d819ffd0.
//!
//! Overlay sites found by reading `src/main.rs` / `src/learned.rs` (the catalog's
//! line numbers had drifted; located by content):
//!
//! | site | today | migratable as data |
//! |------|-------|--------------------|
//! | `run()` ~358: payload non-empty but `HookInput::parse` fails | `Decision::ask(UNREADABLE_PAYLOAD)` | YES -> `overlay-payload-unreadable` (ask) |
//! | `analyse_with_diff()` ~1160: analyser panicked (`Err(_)`) | `Decision::deny(INTERNAL_ERROR_REASON)` | YES -> `overlay-internal-error` (deny) |
//! | `harden_for_subagent()` ~696: Ask inside a subagent | `Deny("...subagent... denied instead of asked ...\n\n{reason}")` | YES -> `overlay-subagent-ask-to-deny` (deny) |
//! | `emit()` ~808: Ask in a registered /flow driver session | `Deny(FLOW_DRIVER_DENY + reason)` | YES -> `overlay-flow-driver-ask-to-deny` (deny) |
//! | `downgrade_on_repeat()` ~1064/1082: 2nd identical Deny | `Ask("{reason}\n\n(2度目の同一要求です。...)")`; a system-harm Deny is returned unchanged | YES -> `overlay-repeat-stays-deny` (deny; was `overlay-repeat-deny-to-ask` until the 2026-12-04 Ask eradication) and `overlay-repeat-system-harm-stays-deny` (deny) |
//! | `learned_overlay()` ~464-526 / `learned.rs:41-81`: learned-approval table (Ask -> Allow/Deny/note) | reads `harness_core::asklearn::read_table(...)`, writes the block log | NO (IO + state) |
//! | `consult_memory()` ~1518: approval memory (Ask -> Allow) | `approve::Store::lookup`, `put_pending`, file fingerprints | NO (IO + state) |
//! | ask-rules (`rules/ask-rules.toml`, `src/askrules/`) | already data, but in the separate `askrules` format with its own engine and learned-table coupling | NOT PINNED (converting it means choosing a new schema; no semantics invented here) |
//! | `varexp_overlay()` ~1171 | already data (`rules/var_expansion_ban.toml`, family VarExpansionBan) | n/a (done) |
//!
//! NOT MIGRATABLE / NOT PINNED, stated explicitly (task rule: pin only what is
//! decidable, invent no semantics):
//!   * learned-approval table and approval memory depend on IO (state files,
//!     fingerprinting of file content) and on prior human answers; a rule file
//!     cannot read them. They stay code that CALLS the rule engine for the
//!     Deny/Ask text at most. Nothing here pins their behaviour.
//!   * ask-rules (human rule sets) are data already; their conversion to the
//!     `ruleengine` schema is left to the implementer/a later row and is not
//!     pinned (UNVERIFIED whether the catalog's "ask-rules" slot means that).
//!   * `INTERNAL_ERROR_REASON` also lives in `rule_id.rs` (classifier uses it by
//!     `contains`); whether the const stays there is the implementer's call.
//!     Only the RULE text is pinned.
//!   * the flow-driver and internal-error rows have no hook-level parity row:
//!     a registered driver session needs a live heartbeat, and the internal
//!     error needs a panic in the analyser; neither is reachable from a plain
//!     payload. Their text is pinned in the rules only (read off the source).
//!
//! FIXED NAMES (the implementer must use exactly these): `Family::PipelineOverlay`
//! listed in `MIGRATED_FAMILIES`; rules in `rules/pipeline_overlay.toml`, every
//! rule `tool = "pipeline_overlay"`; rule ids/decisions/reason fragments in
//! `RULES` below. The placeholder `{overlay.reason}` stands for the reason of
//! the verdict being transformed (inner reason, byte-identical in the output).
//! Facts feeding the rules (session kind, inner verdict, repeat flag, system
//! harm flag) are the implementer's design and are NOT pinned.
//!
//! System-harm: `overlay-repeat-system-harm-stays-deny` is a Deny whose reason is
//! exactly `{overlay.reason}` (unchanged), and the hook-level rows below pin that a
//! system-harm Deny stays Deny through the subagent path and through repeats.
//!
//! The migration-specific asserts (family, rules file, rule ids, no-builders scan,
//! legacy text removed) are RED today. The `hook_*` rows are GREEN today and must
//! stay GREEN.

#[path = "support/bounded.rs"]
mod bounded;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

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

/// `key = "value"` inside the block of `id` (single-line basic string). Unlike
/// the C12 reader this also decodes `\n` (these reasons contain a blank line).
fn field_of(toml: &str, id: &str, key: &str) -> Option<String> {
    let blk = block_of(toml, id)?;
    for l in blk {
        let t = l.trim();
        if let Some(rest) = t.strip_prefix(key) {
            let rest = rest.trim_start();
            if let Some(v) = rest.strip_prefix('=') {
                let v = v.trim();
                let v = v.strip_prefix('"')?.strip_suffix('"')?;
                let mut out = String::new();
                let mut it = v.chars();
                while let Some(c) = it.next() {
                    if c != '\\' {
                        out.push(c);
                        continue;
                    }
                    match it.next() {
                        Some('n') => out.push('\n'),
                        Some('"') => out.push('"'),
                        Some('\\') => out.push('\\'),
                        Some(o) => {
                            out.push('\\');
                            out.push(o);
                        }
                        None => out.push('\\'),
                    }
                }
                return Some(out);
            }
        }
    }
    None
}

/// Source text with `//` comment lines removed (doc comments included).
fn code_only(rel: &str) -> String {
    let src = read_src(rel);
    let mut out = String::new();
    for l in src.lines() {
        if l.trim_start().starts_with("//") {
            continue;
        }
        out.push_str(l);
        out.push('\n');
    }
    out
}

/// Body of the top-level `fn <name>` (from its signature line to the first
/// line that is exactly `}`), comments removed.
fn fn_body(code: &str, name: &str) -> Option<String> {
    let lines: Vec<&str> = code.lines().collect();
    let at = lines.iter().position(|l| {
        l.starts_with(&format!("fn {name}(")) || l.starts_with(&format!("fn {name}<"))
    })?;
    let mut out = String::new();
    for l in &lines[at..] {
        out.push_str(l);
        out.push('\n');
        if *l == "}" {
            break;
        }
    }
    Some(out)
}

struct Rule {
    id: &'static str,
    decision: &'static str,
    fragments: &'static [&'static str],
    placeholders: &'static [&'static str],
}

const RULES: &[Rule] = &[
    // run(): non-empty payload that HookInput::parse rejects.
    Rule {
        id: "overlay-payload-unreadable",
        decision: "ask",
        fragments: &[
            "blastguard could not parse this hook payload, so the tool call was never analysed — refusing to guess. If this recurs, the hook's payload schema has drifted from what Claude Code sends and needs updating.",
        ],
        placeholders: &[],
    },
    // analyse_with_diff(): analyser panicked.
    Rule {
        id: "overlay-internal-error",
        decision: "deny",
        fragments: &[
            "blastguard hit an internal error while analysing this command — refusing rather than allowing it unanalysed. Re-run with a simpler command, or report this.",
        ],
        placeholders: &[],
    },
    // harden_for_subagent(): Ask inside a subagent.
    Rule {
        id: "overlay-subagent-ask-to-deny",
        decision: "deny",
        fragments: &[
            "blastguard: this call was made inside a subagent, where nobody can answer a permission prompt, so it is denied instead of asked. Do not retry it another way. Stop and report the reason below verbatim to your parent agent so a human can decide.\n\n",
        ],
        placeholders: &["{overlay.reason}"],
    },
    // emit(): Ask in a registered /flow driver session.
    Rule {
        id: "overlay-flow-driver-ask-to-deny",
        decision: "deny",
        fragments: &[
            "blastguard: this session is a registered /flow driver, which never gets a permission prompt (user ruling 2026-11-21 「非破壊はAllow、他はDeny」), and this call is not statically safe, so it is denied instead of asked. The exact command is in the blastguard block log. Do not retry it another way; record it and move on.\n\n",
        ],
        placeholders: &["{overlay.reason}"],
    },
    // downgrade_on_repeat(): second identical Deny (not system harm).
    // re-anchored: ruling 2026-12-04 Ask eradication — the repeat used to become
    // an Ask (`overlay-repeat-deny-to-ask`); it now stays a Deny
    // (`overlay-repeat-stays-deny`), never `ask`.
    Rule {
        id: "overlay-repeat-stays-deny",
        decision: "deny",
        fragments: &[
            "\n\n(2度目の同一要求です。Ask は根絶済み (ruling 2026-12-04) のため Deny のままです。別の方法で進めてください。)",
        ],
        placeholders: &["{overlay.reason}"],
    },
    // downgrade_on_repeat(): a system-harm Deny is NEVER downgraded (user
    // ruling 2026-11-07). Pinned as an explicit Deny rule whose reason is the
    // inner reason unchanged.
    Rule {
        id: "overlay-repeat-system-harm-stays-deny",
        decision: "deny",
        fragments: &[],
        placeholders: &["{overlay.reason}"],
    },
];

#[test]
fn pipeline_overlay_family_is_migrated() {
    let fams = format!("{:?}", blastguard::ruleengine::MIGRATED_FAMILIES);
    assert!(
        fams.contains("PipelineOverlay"),
        "Family::PipelineOverlay is not in MIGRATED_FAMILIES: {fams}"
    );
}

#[test]
fn pipeline_overlay_rules_file_exists_with_tool() {
    let f = crate_path("rules/pipeline_overlay.toml");
    assert!(f.is_file(), "rules/pipeline_overlay.toml does not exist");
    let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
    assert!(
        text.contains("tool = \"pipeline_overlay\""),
        "rules/pipeline_overlay.toml has no `tool = \"pipeline_overlay\"` match"
    );
}

/// Every fixed id exists in `rules/pipeline_overlay.toml` with the right
/// decision, tool, byte-identical reason fragments (in order) and placeholders.
/// Exactly the Ask-producing overlays are `ask`; every other one is `deny`.
#[test]
fn every_overlay_rule_defined_with_decision_and_reason() {
    let own = fs::read_to_string(crate_path("rules/pipeline_overlay.toml")).unwrap_or_default();
    let toml = all_rules_text();
    let mut bad = Vec::new();
    for r in RULES {
        if block_of(&toml, r.id).is_none() {
            bad.push(format!("{}: not defined in rules/*.toml", r.id));
            continue;
        }
        if block_of(&own, r.id).is_none() {
            bad.push(format!(
                "{}: not defined in rules/pipeline_overlay.toml",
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
        if field_of(&toml, r.id, "tool").as_deref() != Some("pipeline_overlay") {
            bad.push(format!(
                "{}: tool {:?}, want \"pipeline_overlay\"",
                r.id,
                field_of(&toml, r.id, "tool")
            ));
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
    assert!(bad.is_empty(), "overlay rules wrong: {bad:#?}");
}

/// The system-harm rule must not add text: its reason is the inner reason only.
#[test]
fn system_harm_overlay_rule_adds_no_text() {
    let toml = all_rules_text();
    let reason = field_of(&toml, "overlay-repeat-system-harm-stays-deny", "reason");
    assert_eq!(
        reason.as_deref(),
        Some("{overlay.reason}"),
        "the system-harm overlay must pass the inner reason through unchanged"
    );
}

const BUILDERS: &[&str] = &[
    "Decision::ask(",
    "Decision::deny(",
    "Decision::deny_system_harm(",
    "Decision::Ask(format!",
    "Decision::Deny(format!",
    "Decision::Ask(\"",
    "Decision::Deny(\"",
];

fn builders_in(text: &str) -> Vec<String> {
    let mut left = Vec::new();
    for (n, line) in text.lines().enumerate() {
        for p in BUILDERS {
            if line.contains(p) {
                left.push(format!("line {}: `{p}`: {}", n + 1, line.trim()));
            }
        }
    }
    left
}

/// The migratable overlay functions in `src/main.rs` build no `Decision`
/// themselves any more. Anchored per function (the file also holds pass-through
/// arms and the non-migratable learned/memory code, which are not scanned).
#[test]
fn c4_overlay_functions_build_no_decisions() {
    // Non-vacuity: the detector must fire on a known-positive sample, and every
    // anchor must resolve to a non-trivial body.
    assert!(
        !builders_in("x => Decision::Deny(format!(\"{r}\")),").is_empty(),
        "builder detector is vacuous"
    );
    let code = code_only("src/main.rs");
    let fns = [
        "run",
        "emit",
        "harden_for_subagent",
        "downgrade_on_repeat",
        "analyse_with_diff",
    ];
    let mut left = Vec::new();
    for f in fns {
        let body = fn_body(&code, f).unwrap_or_else(|| panic!("fn {f} not found in src/main.rs"));
        assert!(
            body.lines().count() >= 3,
            "fn {f} body suspiciously short: {body:?}"
        );
        for l in builders_in(&body) {
            left.push(format!("fn {f}: {l}"));
        }
    }
    assert!(
        left.is_empty(),
        "C4 overlay functions still build Decisions: {left:#?}"
    );
}

/// The legacy reason strings are gone from `src/main.rs` code (they live in the
/// rules). Each fragment sits on one source line today (verified by reading the
/// source), so a line scan is faithful.
#[test]
fn legacy_c4_reason_text_removed_from_main() {
    let code = code_only("src/main.rs");
    assert!(
        code.contains("fn harden_for_subagent("),
        "non-vacuity: src/main.rs anchor fn missing"
    );
    let legacy = [
        "this call was made inside a subagent",
        "this session is a registered /flow driver",
        "2度目の同一要求です",
        "blastguard could not parse this hook payload",
    ];
    let still: Vec<&&str> = legacy.iter().filter(|s| code.contains(**s)).collect();
    assert!(
        still.is_empty(),
        "legacy overlay text still in main.rs: {still:?}"
    );
}

// ---------------------------------------------------------------------------
// Hook-level parity rows: GREEN today, must stay GREEN through the migration.
// ---------------------------------------------------------------------------

fn scratch_home(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "bg-c4-{}-{}-{:?}",
        name,
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&d);
    fs::create_dir_all(&d).unwrap();
    d
}

/// `(permissionDecision, reason)`; `("allow", "")` when the hook prints nothing.
fn hook(home: &PathBuf, session: &str, interactive: bool, stdin: &str) -> (String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear().env("HOME", home);
    if !session.is_empty() {
        cmd.env("CLAUDE_CODE_SESSION_ID", session);
    }
    if interactive {
        cmd.env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli");
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, stdin.as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".to_string(), String::new());
    }
    let doc: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"));
    let h = doc
        .get("hookSpecificOutput")
        .unwrap_or_else(|| panic!("no hookSpecificOutput in {stdout}"));
    (
        h["permissionDecision"].as_str().unwrap_or("").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn bash_payload(command: &str, agent_id: Option<&str>) -> String {
    let mut p = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": { "command": command },
    });
    if let Some(a) = agent_id {
        p["agent_id"] = a.into();
    }
    p.to_string()
}

/// An Ask-producing command (unknown wrapper in front of a destructive line).
const ASK_CMD: &str = "my-cleanup-wrapper rm -rf /some/path";
/// A system-harm Deny (the su wrapper over `rm -rf /`).
const HARM_CMD: &str = "su root -c 'rm -rf /'";

const SUBAGENT_PREFIX: &str = "blastguard: this call was made inside a subagent, where nobody can answer a permission prompt, so it is denied instead of asked. Do not retry it another way. Stop and report the reason below verbatim to your parent agent so a human can decide.\n\n";
// re-anchored: ruling 2026-12-04 Ask eradication (the repeat stays a Deny).
const REPEAT_SUFFIX: &str = "\n\n(2度目の同一要求です。Ask は根絶済み (ruling 2026-12-04) のため Deny のままです。別の方法で進めてください。)";
/// Prefix of every former Ask printed as a deny (rules/pipeline_overlay.toml).
const FORMER_ASK_PREFIX: &str = "blastguard: former Ask, denied for autonomous operation (ruling 2026-12-04) — rewrite literally or use the Edit tool; recorded for batch review: ";
const UNREADABLE: &str = "blastguard could not parse this hook payload, so the tool call was never analysed — refusing to guess. If this recurs, the hook's payload schema has drifted from what Claude Code sends and needs updating.";

#[test]
fn hook_interactive_ask_stays_ask() {
    let home = scratch_home("ask");
    let (d, reason) = hook(&home, "", true, &bash_payload(ASK_CMD, None));
    // re-anchored: ruling 2026-12-04 Ask eradication. The interactive Ask is
    // printed as a deny whose reason starts with the former-Ask prefix.
    assert_eq!(
        d, "deny",
        "interactive Ask is now the former-Ask deny; reason: {reason}"
    );
    assert!(
        reason.starts_with(FORMER_ASK_PREFIX),
        "former-Ask prefix missing: {reason}"
    );
    assert!(
        !reason.contains(SUBAGENT_PREFIX),
        "main-session Ask must not carry the subagent prefix: {reason}"
    );
}

#[test]
fn hook_subagent_ask_becomes_deny_with_prefix_and_original_reason() {
    let home = scratch_home("sub");
    let (_, main_reason) = hook(&home, "", true, &bash_payload(ASK_CMD, None));
    // re-anchored: ruling 2026-12-04 Ask eradication — the main-session reason
    // carries the former-Ask prefix; the original Ask reason is what follows it.
    let main_reason = main_reason
        .strip_prefix(FORMER_ASK_PREFIX)
        .unwrap_or(&main_reason)
        .to_string();
    let (d, reason) = hook(&home, "", true, &bash_payload(ASK_CMD, Some("agent-x")));
    assert_eq!(d, "deny", "subagent Ask must be a Deny; reason: {reason}");
    assert!(
        reason.starts_with(SUBAGENT_PREFIX),
        "subagent deny must start with the overlay prefix; got: {reason}"
    );
    assert!(
        reason[SUBAGENT_PREFIX.len()..].starts_with(main_reason.trim_end()),
        "the original Ask reason must follow the prefix verbatim.\nmain: {main_reason}\nsub: {reason}"
    );
}

#[test]
fn hook_system_harm_deny_stays_deny_in_subagent_and_never_gets_the_prefix() {
    let home = scratch_home("harm-sub");
    for agent in [None, Some("agent-x")] {
        let (d, reason) = hook(&home, "", true, &bash_payload(HARM_CMD, agent));
        assert_eq!(
            d, "deny",
            "system harm must be Deny (agent {agent:?}); reason: {reason}"
        );
        assert!(
            !reason.contains(SUBAGENT_PREFIX),
            "a Deny is never rewritten by the subagent overlay: {reason}"
        );
    }
}

#[test]
fn hook_unreadable_payload_is_ask_with_the_pinned_text() {
    let home = scratch_home("unreadable");
    let (d, reason) = hook(&home, "", true, "this is { not a hook payload");
    // re-anchored: ruling 2026-12-04 Ask eradication (the Ask is a former-Ask deny).
    assert_eq!(
        d, "deny",
        "unreadable non-empty payload is now the former-Ask deny; reason: {reason}"
    );
    assert!(
        reason.starts_with(FORMER_ASK_PREFIX),
        "former-Ask prefix missing: {reason}"
    );
    assert!(
        reason.contains(UNREADABLE),
        "unreadable-payload reason text changed: {reason}"
    );
}

#[test]
fn hook_repeat_deny_becomes_ask_with_suffix_once_per_session() {
    let home = scratch_home("repeat");
    let cmd = "git reset --hard";
    let (d1, r1) = hook(&home, "sessA", false, &bash_payload(cmd, None));
    assert_eq!(d1, "deny", "first request must be refused; reason: {r1}");
    assert!(
        !r1.contains(REPEAT_SUFFIX),
        "first refusal carries no repeat suffix"
    );
    let (d2, r2) = hook(&home, "sessA", false, &bash_payload(cmd, None));
    // re-anchored: ruling 2026-12-04 Ask eradication — never handed back as Ask.
    assert_eq!(
        d2, "deny",
        "second identical request stays Deny (never Ask); reason: {r2}"
    );
    assert!(
        r2.ends_with(REPEAT_SUFFIX) && r2.starts_with(r1.trim_end()),
        "repeat Ask = original reason + suffix.\nfirst: {r1}\nsecond: {r2}"
    );
}

#[test]
fn hook_repeat_system_harm_stays_deny_every_time() {
    let home = scratch_home("repeat-harm");
    for n in 1..=3 {
        let (d, reason) = hook(&home, "sessH", false, &bash_payload(HARM_CMD, None));
        assert_eq!(
            d, "deny",
            "request #{n} of a system-harm command must stay Deny; reason: {reason}"
        );
        assert!(
            !reason.contains(REPEAT_SUFFIX),
            "system-harm Deny must never carry the repeat suffix (#{n}): {reason}"
        );
    }
}
