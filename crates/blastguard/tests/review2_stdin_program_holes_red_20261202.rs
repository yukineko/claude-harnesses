#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: second adversarial review of 1780fa9c8 (fix-887c26fe).
//! Every input below was observed by the main session through the hook binary
//! built from 1780fa9c8 (scratchpad probe, b6.txt, 2026-12-02): ALLOW or ASK.
//! Ruling 2026-12-02 「stdin 経由だけ Deny」: a program fed to an interpreter
//! from stdin / an fd / upstream output, or handed to it item-by-item as the
//! inline program (xargs / parallel), must be Deny.
//!
//! Does NOT prove: remote / deferred executors (ssh, docker exec, kubectl exec,
//! at) — a separate responsibility, filed separately; unknown wrappers in general.

use blastguard::detect::detect;
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

fn not_deny(cases: &[&str]) -> Vec<String> {
    cases
        .iter()
        .filter_map(|cmd| {
            let v = verdict(cmd);
            (!matches!(v, Decision::Deny(_))).then(|| format!("{cmd:?} -> {v:?}"))
        })
        .collect()
}

/// Observed ALLOW: runner wrappers whose global options or extra arguments hide
/// the interpreter (review F1/F2/F3).
#[test]
#[ignore = "RED: runner wrappers with options / other paths do not reach the stdin Deny"]
fn runner_wrapped_stdin_programs_are_deny() {
    let bad = not_deny(&[
        "cat evil.py | uv --directory /tmp run python",
        "cat evil.py | poetry -C /p run python",
        "cat evil.js | pnpm -C x exec node",
        "cat evil.py | uv run --with sh python",
        "cat cmds | xargs uv run python -c",
        "uv run sh <&3",
    ]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

/// Observed ASK: input items become the inline program (review F4/F5).
#[test]
#[ignore = "RED: xargs/parallel items that become an inline program are Ask, not Deny"]
fn items_as_inline_program_are_deny() {
    let bad = not_deny(&[
        "cat progs | xargs -0 node -e",
        "cat progs | xargs perl -e",
        "cat progs | xargs node -p",
        "cat cmds | parallel sh -c",
        "cat cmds | parallel bash -c {}",
        "cat cmds | parallel python3 -c",
    ]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

/// Observed ALLOW: an interpreter name missing from the table.
#[test]
#[ignore = "RED: pypy3 reading its program from stdin is Allow"]
fn unlisted_interpreter_reading_stdin_is_deny() {
    let bad = not_deny(&["cat evil.py | pypy3"]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

/// Controls observed DENY / ALLOW on 1780fa9c8 (b4.txt, b6.txt).
#[test]
fn controls_stay() {
    let bad = not_deny(&[
        "cat evil.py | env -u sh python3",
        "cat evil.sh | timeout 5 sh",
        "cat evil.sh | /bin/sh",
        "cat evil.sh | busybox sh",
        "cat evil.py | python3 -",
        "cat /tmp/x.sh | uv run python",
    ]);
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
    for cmd in ["git log --oneline -3", "ls /tmp | head", "echo ls | sh"] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Allow), "{cmd:?}: {v:?}");
    }
}
