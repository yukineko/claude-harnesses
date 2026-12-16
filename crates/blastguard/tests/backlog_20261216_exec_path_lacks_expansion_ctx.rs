#![allow(clippy::expect_used)]
//! RED repro (observed 2026-12-16, fail-open tag): the python stdin exec/eval path of the
//! literal scan (payload.rs, `has_dynamic_code_execution` true -> literal scan) receives no
//! expansion context (fixed Unknown), so condition (2a) of the b0828560 `${CLAUDE_PLUGIN_ROOT}`
//! exclusion is never observed/judged there. Under R1's meaning, a top-level program with a
//! quoted heredoc (no expansion), no shell launch / expansion call, no `..` must be excluded
//! (not Deny); today the context is Unknown, so it is Denied.
//! Follow-up of bg-b0828560 R2 "fail observation (2a)", which could not be observed.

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

fn exec_program(quote: &str) -> String {
    format!(
        "python3 - <<{quote}\nimport json\nimport yaml\nexec(\"open('${{CLAUDE_PLUGIN_ROOT}}/bin/x','w').write('')\")\nEOF"
    )
}

#[test]
#[ignore = "RED(e6d01a9f): python exec/eval path of literal scan gets no expansion ctx, (2a) never judged (backlog id pending)"]
fn quoted_heredoc_exec_plugin_root_bin_is_not_deny() {
    let cmd = exec_program("'EOF'");
    let d = scoped(&cmd);
    assert!(
        !matches!(d, Decision::Deny(..)),
        "expected not Deny (R1 exclusion), got {d:?}\n{cmd}"
    );
}

/// Regression guard (no ignore): unquoted heredoc expands `${CLAUDE_PLUGIN_ROOT}` in the
/// shell, so condition (2a) fails and the program must not be Allow.
#[test]
fn unquoted_heredoc_exec_plugin_root_bin_is_not_allow() {
    let cmd = exec_program("EOF");
    let d = scoped(&cmd);
    assert!(
        matches!(d, Decision::Deny(..) | Decision::Ask(..)),
        "expected Deny or Ask, got {d:?}\n{cmd}"
    );
}
