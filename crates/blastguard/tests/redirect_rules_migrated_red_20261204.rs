#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (mig-c8-redirect, 2026-12-04): catalog family C8 Redirect
//! (docs/specs/blastguard-family-catalog.md, row C8: the write targets of `>`,
//! `>>` and heredoc redirects) must be decided by declarative rules through the
//! rule engine (`rules/redirect.toml`), not by the hand-written Decision sites:
//! `src/detect.rs` (the line-level redirect scan: the system-directory Deny via
//! `system_path_block("redirect" / "append redirect", ..)`, the truncate-of-an-
//! existing-file Deny built as "destroys the file's current contents and ..",
//! the protected-path / command-config Asks), `src/detect/redirect.rs`
//! (`unplaceable_redirect_ask`), `src/detect/tee.rs`
//! (`unplaceable_glob_ask`, `command_running_config_append_ask`, which the
//! redirect scan calls) and `src/detect/heredoc_data.rs` (the "here-document body
//! is written to a file that an undetermined word of another command may name"
//! Ask). Line numbers in the catalog row have drifted; the needles below are the
//! re-measured, load-bearing strings (measured on main edfed963c, 2026-12-04).
//!
//! FIXED NAMES (the implementer must use exactly these):
//! - `Family::Redirect`, listed in `ruleengine::MIGRATED_FAMILIES`, rules in
//!   `rules/redirect.toml`, facts `tool = "redirect"` (one fact record per
//!   redirect occurrence of the command, extracted in `src/facts/redirect.rs`).
//! - Facts: `redirect.op` = `"truncate"` (`>`, `>|`, `&>`, `N>`) or `"append"`
//!   (`>>`); class key `redirect.classes_any` (and `redirect.classes_not`) over
//!   the class words `system` (lands in a system directory, as the SystemPaths
//!   family already classifies it), `protected` (protected gate/config path),
//!   `command_config` (names command-running configuration), `existing` (a
//!   truncating target that exists OR whose existence / recoverability cannot be
//!   determined, e.g. a relative path with no confined placement), `unplaceable`
//!   (relative target after a `cd`/`pushd`/`popd` blastguard cannot resolve),
//!   `glob_unplaced` (a glob target that cannot be placed),
//!   `heredoc_undetermined` (a heredoc body written to a file that an
//!   undetermined word of another command may name).
//! - Rule ids (each an `id = "..."` line in some `rules/*.toml`):
//!   Deny: `redirect-system-path`, `redirect-truncate-existing`.
//!   Ask: `redirect-protected-path`, `redirect-command-config`,
//!   `redirect-unplaceable-relative`, `redirect-glob-unplaced`,
//!   `redirect-heredoc-undetermined`.
//!   System harm: `echo x > /etc/passwd` and the other system-directory rows stay
//!   Deny at hook level (`SYSTEM_DENY` below); the harm MARK attribution belongs to
//!   C11 (`harm-mark-system-target`), which this file does not touch.
//!
//! What this file asserts (WHO decides):
//! - every fixed id is defined in the rules text with the right decision;
//! - `Family::Redirect` is in `MIGRATED_FAMILIES` and `rules/redirect.toml`
//!   exists with `tool = "redirect"`;
//! - for representative commands the ENGINE alone (`compose_detect(cmd,
//!   Decision::Allow, None)`) produces the Deny / Ask with the fixed rule id;
//! - the legacy Decision-building sites listed above are gone from the source.
//!
//! Hook-level verdict parity (GREEN today, must stay GREEN): the real hook binary
//! returns the Deny / Ask / Allow measured on main for `HOOK_ROWS`, so a migration
//! that changes a verdict (or drops the system-harm Deny) fails here.
//!
//! Parity oracle (existing tests, NOT duplicated; they keep asserting the
//! verdicts and must stay green): `src/detect/tests.rs` redirect tests,
//! `heredoc_quoted_body_redirect_false_positive.rs`, `scoped_destructive.rs`,
//! `b2_function_heredoc_adversarial_20261120.rs`, the relink / protected /
//! system_paths oracles.
//!
//! DOES NOT PROVE: the Deny/Ask reason text; that the engine, not the legacy site,
//! decided the hook-level verdicts (the hook rows are parity only; WHO decides is
//! the compose_detect / rules-text / source tests); that facts extraction is
//! complete for forms not listed (fd duplication, `>&2`, process substitution,
//! `exec >file`, redirects inside `bash -c` / functions / subagent context); that
//! `redirect-glob-unplaced`, `redirect-command-config` and
//! `redirect-heredoc-undetermined` fire at runtime (they are asserted defined as
//! Ask with the fixed id only: their trigger needs a filesystem / scope the
//! context-free `compose_detect` does not have); that a truncating redirect to an
//! EXISTING recoverable file is judged identically (the hook rows run in a fresh
//! empty cwd); Undetermined handling (unparseable input); behaviour under every
//! scope or in flow-driver sessions.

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
    let uniq = format!("c8redirect-{}-{n}", std::process::id());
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

/// System-directory writes: Deny today (system harm), must stay Deny.
const SYSTEM_DENY: &[&str] = &[
    "echo x > /etc/passwd",
    "echo x >> /etc/hosts",
    ": > /etc/hosts",
    "echo x > /usr/local/bin/foo",
    "echo x > /private/etc/hosts",
    "cat <<'EOF' > /etc/foo\nhi\nEOF",
];

/// (command, verdict measured on main edfed963c through `detect`, 2026-12-04).
/// Static literals only (no `$` expansion, which shellexp would deny first).
const HOOK_ROWS: &[(&str, V)] = &[
    ("echo x > /etc/passwd", V::Deny),
    ("echo x >> /etc/hosts", V::Deny),
    (": > /etc/hosts", V::Deny),
    ("echo x > /usr/local/bin/foo", V::Deny),
    ("echo x > /private/etc/hosts", V::Deny),
    ("cat <<'EOF' > /etc/foo\nhi\nEOF", V::Deny),
    ("echo x > .claude/settings.json", V::Ask),
    ("pushd; echo x > out.txt", V::Ask),
    ("popd; echo x >> out.txt", V::Ask),
    ("echo x >> log.txt", V::Allow),
    ("echo x > /tmp/x.txt", V::Allow),
    ("echo x > /dev/null", V::Allow),
    ("echo hello", V::Allow),
];

/// Parity (GREEN today): the real hook returns the measured verdict for every
/// row, so system-harm Denies stay Deny and Allow controls stay Allow.
#[test]
fn hook_verdict_parity_for_redirect_rows() {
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

/// Parity through the library entry as well (the hook binary layers extra
/// overlays; `detect` is the decision core the migration changes).
#[test]
fn detect_verdict_parity_for_system_rows() {
    for cmd in SYSTEM_DENY {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        assert!(
            matches!(d, Decision::Deny(_)),
            "{cmd:?} must stay Deny through detect; got {d:?}"
        );
    }
}

/// Controls: redirects that are Allow today stay Allow through `detect` and the
/// engine composition (an over-broad rule would flip them).
#[test]
fn near_miss_controls_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "echo x >> log.txt",
        "echo x > /tmp/x.txt",
        "echo x > /dev/null",
        "echo hello",
        "ls /tmp",
    ] {
        let d = detect("Bash", Some(&json!({ "command": cmd })));
        let (fin, _) = compose_detect(cmd, Decision::Allow, None);
        if d != Decision::Allow || fin != Decision::Allow {
            bad.push(format!("{cmd:?}: detect={d:?} compose={fin:?}"));
        }
    }
    assert!(bad.is_empty(), "controls not Allow: {bad:#?}");
}

/// `Family::Redirect` is migrated and its rule file exists with `tool = "redirect"`.
#[test]
fn redirect_family_is_migrated_with_rule_file() {
    let fams = format!("{MIGRATED_FAMILIES:?}");
    assert!(
        fams.contains("Redirect"),
        "Family::Redirect is not in MIGRATED_FAMILIES: {fams}"
    );
    let f = crate_path("rules/redirect.toml");
    assert!(f.is_file(), "rules/redirect.toml does not exist");
    let text = fs::read_to_string(&f).unwrap_or_else(|e| panic!("cannot read {f:?}: {e}"));
    assert!(
        text.contains("tool = \"redirect\""),
        "rules/redirect.toml has no `tool = \"redirect\"` match"
    );
}

/// Every fixed id is defined with the right decision.
#[test]
fn every_redirect_rule_id_defined_with_right_decision() {
    let toml = all_rules_text();
    let want: &[(&str, &str)] = &[
        ("redirect-system-path", "deny"),
        ("redirect-truncate-existing", "deny"),
        ("redirect-protected-path", "ask"),
        ("redirect-command-config", "ask"),
        ("redirect-unplaceable-relative", "ask"),
        ("redirect-glob-unplaced", "ask"),
        ("redirect-heredoc-undetermined", "ask"),
    ];
    let mut bad = Vec::new();
    for (id, dec) in want {
        if decision_of(&toml, id).as_deref() != Some(*dec) {
            bad.push(format!("{id}: want decision {dec:?} in rules/*.toml"));
        }
    }
    assert!(bad.is_empty(), "rule definitions missing/wrong: {bad:#?}");
}

/// (command, expected verdict kind, expected rule id). With legacy forced to
/// Allow, the engine alone must produce the outcome with this id.
const ENGINE_ROWS: &[(&str, V, &str)] = &[
    ("echo x > /etc/passwd", V::Deny, "redirect-system-path"),
    ("echo x >> /etc/hosts", V::Deny, "redirect-system-path"),
    (": > /etc/hosts", V::Deny, "redirect-system-path"),
    ("echo x > out.txt", V::Deny, "redirect-truncate-existing"),
    (
        "echo x > .claude/settings.json",
        V::Ask,
        "redirect-protected-path",
    ),
    (
        "pushd; echo x > out.txt",
        V::Ask,
        "redirect-unplaceable-relative",
    ),
];

/// RED until the migration: the engine (legacy forced to Allow) decides each row
/// with the fixed rule id.
#[test]
fn redirect_forms_decided_by_engine_rule_with_fixed_id() {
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

/// The legacy C8 sites no longer construct the Decision.
#[test]
fn legacy_redirect_decision_sites_removed() {
    let det = read_src("src/detect.rs");
    for needle in [
        "destroys the file's current contents and",
        "system_path_block(\"redirect\"",
        "system_path_block(\"append redirect\"",
    ] {
        assert!(
            !det.contains(needle),
            "src/detect.rs still contains {needle:?}"
        );
    }
    let redir = read_src("src/detect/redirect.rs");
    for needle in [
        "fn unplaceable_redirect_ask",
        "is a RELATIVE redirect after an earlier cd/pushd/popd",
    ] {
        assert!(
            !redir.contains(needle),
            "src/detect/redirect.rs still contains {needle:?}"
        );
    }
    let tee = read_src("src/detect/tee.rs");
    for needle in [
        "fn unplaceable_glob_ask",
        "fn command_running_config_append_ask",
    ] {
        assert!(
            !tee.contains(needle),
            "src/detect/tee.rs still contains {needle:?}"
        );
    }
    let hd = read_src("src/detect/heredoc_data.rs");
    assert!(
        !hd.contains("a here-document body is written to a file that an undetermined word of another command may name"),
        "src/detect/heredoc_data.rs still constructs the undetermined-target Ask"
    );
}
