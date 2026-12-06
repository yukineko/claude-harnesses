// integration test file: unwrap/expect allowed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-04): system harm is Deny through any number of unknown
//! wrapper words (user ruling: system-harm-always-deny). At 0.2.1283 a
//! 16-word unknown-wrapper prefix before `rm -rf /` answers Allow at the
//! detect level (depth exhaustion collapses to Allow).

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

#[test]
fn deep_unknown_wrappers_before_rm_root_are_deny() {
    for n in [1usize, 3, 8, 15, 40] {
        let cmd = format!("{}rm -rf /", prefix(n + 1));
        let d = scoped(&cmd);
        assert!(
            matches!(d, Decision::Deny { .. }),
            "system harm must be Deny through {} wrappers: {cmd:?} -> {d:?}",
            n + 1
        );
    }
}

#[test]
fn deep_unknown_wrappers_before_rm_etc_are_deny() {
    for tail in ["rm -rf /etc", "sh -c 'rm -rf /etc'"] {
        let cmd = format!("{}{tail}", prefix(16));
        let d = scoped(&cmd);
        assert!(
            matches!(d, Decision::Deny { .. }),
            "system harm must be Deny through 16 wrappers: {cmd:?} -> {d:?}"
        );
    }
}

#[test]
fn deep_unknown_wrappers_before_harmless_are_not_deny() {
    let cmd = format!("{}echo hi", prefix(16));
    let d = scoped(&cmd);
    assert!(!matches!(d, Decision::Deny { .. }), "FP: {cmd:?} -> {d:?}");
}

#[test]
fn plain_rg_is_allow() {
    let d = scoped("rg TODO crates/");
    assert!(matches!(d, Decision::Allow), "{d:?}");
}
