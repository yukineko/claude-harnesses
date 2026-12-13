//! Stage-3 piece 14 (D-8 / D-10): `/fde:loop` must be self-contained.
//!
//! `/flow` becomes a skill-only shim, so `skills/loop/SKILL.md` can no longer
//! defer Step 0.5 (autonomy / `condukt policy answer --resolve`) or the
//! flow-watch arguments / events to `crates/flow/skills/flow/SKILL.md`.
#![allow(clippy::panic)]

use std::fs;
use std::path::PathBuf;

fn skill() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/loop/SKILL.md");
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{} must exist: {e}", p.display()))
}

fn must_contain(md: &str, needle: &str) {
    assert!(
        md.contains(needle),
        "skills/loop/SKILL.md must contain `{needle}` (self-contained loop, P14)"
    );
}

#[test]
fn does_not_reference_the_flow_crate_or_flow_skill() {
    let md = skill();
    for banned in ["crates/flow/", "flow skill", "flow/SKILL.md"] {
        assert!(
            !md.contains(banned),
            "skills/loop/SKILL.md must not defer to `{banned}`; the flow skill is a shim after P14"
        );
    }
}

#[test]
fn step0_5_autonomy_resolution_is_inlined() {
    let md = skill();
    must_contain(&md, "condukt policy answer --resolve");
    must_contain(&md, "condukt state autonomy-check");
}

#[test]
fn four_outcomes_with_exit_codes_are_documented() {
    let md = skill();
    for outcome in ["auto", "deny", "reject", "cancel"] {
        assert!(
            md.contains(&format!("**{outcome}**")) || md.contains(&format!("{outcome}:")),
            "outcome `{outcome}` must be documented (as **{outcome}** or `{outcome}:`)"
        );
    }
    // exit codes 0/3/4/5 appear paired with their outcome, either in a table
    // row or a `case` arm.
    for (code, outcome) in [(0, "auto"), (3, "deny"), (4, "reject"), (5, "cancel")] {
        let ok = md.lines().any(|l| {
            l.contains(outcome)
                && (l.contains(&format!("| {code} |"))
                    || l.trim_start().starts_with(&format!("{code})")))
        });
        assert!(ok, "no line pairs outcome `{outcome}` with exit {code}");
    }
}

#[test]
fn flow_watch_invocation_is_inlined() {
    let md = skill();
    let line = md
        .lines()
        .find(|l| l.contains("flow-watch") && l.contains("--session") && l.contains("--project"))
        .unwrap_or_else(|| panic!("no line invokes flow-watch with --session and --project"));
    assert!(
        line.contains("CLAUDE_PLUGIN_ROOT"),
        "uses the bundled copy: {line}"
    );
    must_contain(&md, "timeout_ms");
}

#[test]
fn flow_watch_events_are_inlined() {
    let md = skill();
    for ev in [
        "RELAY",
        "TASK-STALL",
        "STATE",
        "WATCH-UNOWNED",
        "HEARTBEAT-FAILED",
    ] {
        must_contain(&md, ev);
    }
}

#[test]
fn circuit_check_runs_without_compaction_axis() {
    let md = skill();
    must_contain(&md, "condukt circuit check");
    must_contain(&md, "--no-compaction-axis");
}
