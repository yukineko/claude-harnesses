#![allow(clippy::expect_used)]
//! RED repro (observed 2026-12-16): a Bash `python3 - <<'EOF'` whose program text
//! contains the JSON string `"${CLAUDE_PLUGIN_ROOT}/bin/fde session-start"` and which
//! rewrites a tracked file (the original target was crates/fde/hooks/hooks.json, which is a
//! separate Q4 deny-target; this fixture uses docs/settings.json to isolate the /bin scan) inside the session's own non-main worktree was Denied:
//! "the python program text names the system path `/bin/fde` (literal scan, policy
//! section 3) — a file in a system directory; ...". `${CLAUDE_PLUGIN_ROOT}/bin/fde` is
//! a plugin-relative path, not `/bin`. Expected: not Deny (ruling 2026-12-15: a single
//! tracked write is Allow).
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

const WT: &str = "/Users/yuki/src/iro/.claude/worktrees/perf-blackbox";

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(WT),
        Some(WT),
        Some("/Users/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd, "cwd": WT })), &roots)
}

fn program(needle: &str, imports: &str) -> String {
    format!(
        "python3 - <<'EOF'\n{imports}\np = '{WT}/docs/settings.json'\nd = json.load(open(p))\nd['x'] = \"{needle}\"\nopen(p, 'w').write(json.dumps(d))\nEOF"
    )
}

#[test]
#[ignore = "RED(b0828560): backlog (id pending) plugin-relative ${CLAUDE_PLUGIN_ROOT}/bin/ in python text is Denied as system path /bin/"]
fn plugin_root_bin_in_python_text_is_not_deny() {
    let cmd = program(
        "${CLAUDE_PLUGIN_ROOT}/bin/fde session-start",
        "import json\nimport yaml",
    );
    let d = scoped(&cmd);
    assert!(
        !matches!(d, Decision::Deny(..)),
        "expected not Deny, got {d:?}\n{cmd}"
    );
}

/// Control: same program (non-stdlib import, so the literal scan is reached) without the
/// plugin-relative string is not Deny (passes today). Also with stdlib-only imports the
/// scan is not reached, so the repro needs the non-stdlib import (measured 2026-12-16).
#[test]
fn control_same_program_without_bin_string_is_not_deny() {
    let cmd = program("session-start", "import json\nimport yaml");
    let d = scoped(&cmd);
    assert!(
        !matches!(d, Decision::Deny(..)),
        "control: got {d:?}\n{cmd}"
    );
}
