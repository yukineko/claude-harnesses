//! Stage-3 piece 14 (D-8 / D-10): `/flow` is a skill-only shim that sends the
//! user to `/fde:loop`. The Stop hook (`flow stop-gate`) is removed; fde's
//! stop-gate P-driver replaces it.

use std::fs;
use std::path::PathBuf;

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let p = crate_dir().join(rel);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("{} must exist: {e}", p.display()))
}

#[test]
fn hooks_json_has_no_stop_entry() {
    let raw = read("hooks/hooks.json");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("hooks.json must parse");
    let hooks = v.get("hooks").and_then(|h| h.as_object());
    if let Some(h) = hooks {
        assert!(
            !h.contains_key("Stop"),
            "flow hooks.json must not register a Stop hook"
        );
    }
}

#[test]
fn hooks_json_does_not_reference_stop_gate() {
    let raw = read("hooks/hooks.json");
    assert!(
        !raw.contains("stop-gate"),
        "hooks.json still references stop-gate: {raw}"
    );
}

#[test]
fn skill_names_fde_loop_as_replacement() {
    let md = read("skills/flow/SKILL.md");
    assert!(md.contains("/fde:loop"), "shim must name /fde:loop");
}

#[test]
fn skill_is_short() {
    let md = read("skills/flow/SKILL.md");
    let n = md.lines().count();
    assert!(n <= 40, "shim SKILL.md must be <= 40 lines, got {n}");
}

#[test]
fn skill_no_longer_contains_the_loop_body() {
    let md = read("skills/flow/SKILL.md");
    for banned in [
        "backlog driver register",
        "condukt policy answer",
        "condukt circuit check",
        "flow-watch",
        "flow stop-gate",
    ] {
        assert!(
            !md.contains(banned),
            "shim SKILL.md must not contain `{banned}`"
        );
    }
}
