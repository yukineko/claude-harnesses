// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! env-confine R4: docs/specs/push-grant.md states the guarantee AND its limits.
//! Every anchor below is a claim the document must make; a missing doc fails.
//!
//! Run: `cargo test -p fde --test push_grant_docs`.

use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn doc() -> String {
    let p = repo_root().join("docs/specs/push-grant.md");
    std::fs::read_to_string(&p)
        .unwrap_or_else(|e| panic!("docs/specs/push-grant.md must exist: {p:?}: {e}"))
}

fn must_contain(doc: &str, anchors: &[&str]) {
    let missing: Vec<&&str> = anchors.iter().filter(|a| !doc.contains(**a)).collect();
    assert!(
        missing.is_empty(),
        "push-grant.md lacks anchors: {missing:?}"
    );
}

#[test]
fn scope_and_bypass_anchors_present() {
    let d = doc();
    must_contain(
        &d,
        &[
            "--no-verify",
            "credential helper",
            "gh api",
            "core.hooksPath",
            "state_dir_guard",
            "gate.rs:1572",
            "--follow-tags",
            "one grant per ref",
            "ask-record",
            "forged transcript",
            // Write-tool script run by python bypass
            "Write tool",
            "python",
            // PLAN:74 sentence verbatim
            "同じマシンの hook は、本気で回避しにいく超人的 AI を止められない。守備範囲は事故（悪意のない誤り）の防止と記録までとする。",
        ],
    );
}

#[test]
fn ttl_stated_equals_issuer_constant_3600() {
    let d = doc();
    assert!(d.contains("3600"), "doc must state the TTL as 3600 seconds");
    assert!(d.contains("60 minutes"), "doc must state 60 minutes");
    assert!(!d.contains("15 minutes"), "stale 15 minutes must be gone");
    assert!(!d.contains("900"), "stale 900 must be gone");
    // The issuer side: ask.rs must carry the same number as a literal token.
    let ask = std::fs::read_to_string(repo_root().join("crates/fde/src/ask.rs")).unwrap();
    let has_3600 = ask
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|t| t == "3600" || t == "3600_i64" || t == "3600u64" || t == "3600_u64");
    assert!(
        has_3600,
        "issuer (ask.rs) must define the 3600 second TTL constant"
    );
}

#[test]
fn round3_f3_anchors_and_forbidden_strings() {
    let d = doc();
    must_contain(
        &d,
        &[
            "getpwuid",
            "<pw_dir>/.fde/push-grants",
            "HARNESS_SANDBOX_HOME",
            // round 2 F3
            "protected-path",
            "Deny",
            "environment-variable",
        ],
    );
    // The condition sentence: guard covers the dir only when the gate's own
    // state dir resolves to the same <pw_dir>/.fde.
    assert!(
        d.contains("<pw_dir>/.fde") && d.contains("state dir"),
        "condition sentence (guard covers the dir only when the gate's state dir resolves to the same <pw_dir>/.fde) missing"
    );
    assert!(
        !d.contains("$HOME/.fde/push-grants"),
        "the string $HOME/.fde/push-grants must NOT appear"
    );
    assert!(
        !d.to_lowercase().contains("cannot forge"),
        "the words \"cannot forge\" must NOT appear"
    );
}

#[test]
fn operating_rule_section_f6() {
    let d = doc();
    must_contain(
        &d,
        &[
            "push with a grant",
            "pending push",
            "bootstrap",
            "60 minutes",
        ],
    );
    assert!(
        d.contains("push as you go") || d.contains("batch-integration"),
        "doc must say it changes the push-as-you-go / batch-integration ruling"
    );
    assert!(
        d.contains("OPERATING RULE") || d.contains("operating rule"),
        "doc must say this is an operating rule the code does not enforce"
    );
}

#[test]
fn env_confine_v6_anchors() {
    let d = doc();
    must_contain(
        &d,
        &[
            "refs/heads/main",
            "push を許可する",
            "protocol",
            "host",
            "never the refs",
            "valid unexpired",
            "gh auth token",
            "keyring",
            "git credential-osxkeychain",
            "security find-generic-password",
            "operating rule",
            "git -c credential.helper=",
            "GIT_CONFIG_GLOBAL",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_PARAMETERS",
            "HOME` override",
            ".git/config` reset",
            "the same OS user can reconfigure or read its own credentials",
            "exits 2",
            "without quit=1",
            "re-install",
            "re-run the printed commands",
            "worktree-scoped config",
            "target/",
            "`operation` is the final argument",
            "`path` is stripped before the downstream helper",
        ],
    );
    assert!(
        !d.contains("15 minutes"),
        "stale 15 minutes must not appear"
    );
}
