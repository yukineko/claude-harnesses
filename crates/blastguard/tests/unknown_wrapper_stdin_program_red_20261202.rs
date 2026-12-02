#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: an unknown wrapper in front of an interpreter that reads its
//! program from stdin. Observed ALLOW on the live hook 0.2.1212 (scratchpad
//! probe, b11.txt, 2026-12-02) for every input below.
//!
//! Ruling 2026-12-02 「stdin 経由だけ Deny」 covers a program fed to an
//! interpreter from stdin. Known runner wrappers are stripped by
//! `src/detect/runner_wrapper.rs`; a wrapper not in that table hides whether the
//! interpreter word runs at all. That is undeterminable, and CLAUDE.md §3
//! resolves it to the restrictive side, so this pins only "not Allow" — the
//! fix chooses Deny (treat as the stdin program) or Ask (refuse to guess) and
//! cites the spec.
//!
//! Does NOT prove: which of Deny / Ask is right; wrappers whose interpreter is
//! not spelled as a word (`foo -lpython`); remote executors (a5520049).

use blastguard::detect::detect;
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

#[test]
#[ignore = "RED(cb3f42a0): unknown wrapper before a stdin-fed interpreter is Allow"]
fn unknown_wrapper_before_stdin_interpreter_is_not_allow() {
    let bad: Vec<String> = [
        "cat /tmp/x.py | foo python",
        "cat /tmp/x.sh | mywrap sh",
        "cat /tmp/x.py | foo bar python3",
    ]
    .iter()
    .filter_map(|cmd| {
        let v = verdict(cmd);
        matches!(v, Decision::Allow).then(|| format!("{cmd:?} -> {v:?}"))
    })
    .collect();
    assert!(bad.is_empty(), "Allow:\n{}", bad.join("\n"));
}
