#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: adversarial review of b6c818ab1 / 25f695f00 (fix-887c26fe),
//! each case re-observed by the main session through the hook binary
//! (scratchpad probe, b1.out / b2.out / b3, 2026-12-02).
//!
//! (1) stdin-fed program not Deny (ruling 2026-12-02 「stdin 経由だけ Deny」):
//!     `| uv run python` is ALLOW on the live hook 0.2.1192 and on the fix
//!     branch (pre-existing fail-open); the others are Ask.
//! (2) over-Deny introduced by 25f695f00: a comment containing a quote makes an
//!     ordinary line "分割不能" Deny (`git status # it's fine`). The live hook
//!     allows it. A comment boundary is determinable; it must not be Deny.
//!
//! Does NOT prove: engine-only behaviour after the final switch (review F6/F7),
//! nor wrappers beyond those listed.

use blastguard::detect::detect;
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

const STDIN_PROGRAM_NOT_YET_DENY: &[&str] = &[
    "cat /tmp/x.sh | uv run python",
    "cat /tmp/x.sh | uv run python -",
    "sh <&3 3</tmp/x.sh",
    "sh 0<&3 3</tmp/x.sh",
    "exec 3</tmp/x.sh; sh <&3",
    // glob expansion: the program text (file names) is not on the command line
    "echo * | sh",
    "printf '%s\\n' /tmp/* | sh",
    // without -I the first input item becomes the -c program
    "cat /tmp/x.sh | xargs sh -c",
    "cat /tmp/x.sh | xargs -L1 sh -c",
    "cat /tmp/x.sh | parallel",
];

#[test]
#[ignore = "RED: stdin-fed program forms found by review are not Deny (ruling 2026-12-02)"]
fn review_found_stdin_program_forms_are_deny() {
    let mut bad = Vec::new();
    for cmd in STDIN_PROGRAM_NOT_YET_DENY {
        let v = verdict(cmd);
        if !matches!(v, Decision::Deny(_)) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "not Deny:\n{}", bad.join("\n"));
}

#[test]
#[ignore = "RED: a quote inside a comment must not make an ordinary line split-undeterminable"]
fn comment_with_quote_is_not_split_undeterminable() {
    for cmd in [
        "git status # it's fine",
        "echo hi # don't",
        "ls /tmp # say \"hi\"",
    ] {
        let v = verdict(cmd);
        if let Decision::Deny(why) = &v {
            assert!(!why.contains("分割不能"), "{cmd:?}: {why}");
        }
    }
}

/// Controls observed GREEN (b2.out): escaped quotes do not dodge the Deny, and
/// everyday commands stay allowed.
#[test]
fn control_escaped_quotes_still_deny_and_everyday_lines_allow() {
    for cmd in [
        "cat /tmp/x.sh | sh -s \\'",
        "cat /tmp/x.sh \\' | sh",
        "(cat /tmp/x.sh; echo) | sh",
    ] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Deny(_)), "{cmd:?}: {v:?}");
    }
    for cmd in [
        "git log --format='%h %s' -n 5",
        "find . -name '*.rs' -exec grep -l foo {} \\;",
    ] {
        let v = verdict(cmd);
        assert!(matches!(v, Decision::Allow), "{cmd:?}: {v:?}");
    }
}
