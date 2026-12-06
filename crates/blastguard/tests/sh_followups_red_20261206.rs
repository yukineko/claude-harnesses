// integration test file: unwrap/expect allowed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-06): follow-ups to the unknown-wrapper work (memory:
//! system-harm-always-deny). Every case asserts Deny.
//!
//! B2: bare top-level `"$X" rm -rf /etc` (no wrapper) is Ask today.
//! B3: `cd /` before `;` is not carried across segments behind an unknown
//! wrapper, so `rm -rf etc` answers Ask ("confined to") instead of Deny.

use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn scoped(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

fn prefix(n: usize) -> String {
    (0..n).map(|i| format!("w{i} ")).collect::<String>()
}

fn assert_deny(cmd: String, label: &str) {
    let d = scoped(&cmd);
    assert!(
        matches!(d, Decision::Deny { .. }),
        "{label}: expected Deny, got {d:?} for {cmd:?}"
    );
}

#[test]
fn bare_quoted_expansion_then_rm_rf_etc_is_deny() {
    let dollar = '$';
    assert_deny(
        format!("\"{dollar}X\" rm -rf /etc"),
        "bare quoted expansion",
    );
}

#[test]
fn ten_words_cd_root_then_rm_rf_etc_is_deny() {
    assert_deny(format!("{}cd / ; rm -rf etc", prefix(10)), "cd / carried");
}
