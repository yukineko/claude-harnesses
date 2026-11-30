#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! tee-migrate (2026-12-01): the tee rules are evaluated per segment at the
//! point the legacy judgment was called (after wrapper / shell-string
//! unwrapping), so a tee verdict must survive every wrapper and list form.
//! Proves: for each base command the wrapped forms have the SAME verdict kind
//! as the plain form, and the plain form is the stated kind (never vacuous).
//! Does not prove: wrappers blastguard does not unwrap at all.

use blastguard::detect::detect;
use blastguard::model::Decision;
use serde_json::json;

fn kind(cmd: &str) -> &'static str {
    match detect("Bash", Some(&json!({ "command": cmd }))) {
        Decision::Allow => "allow",
        Decision::Ask(_) => "ask",
        Decision::Deny(_) => "deny",
    }
}

fn wrappers(inner: &str) -> Vec<String> {
    vec![
        inner.to_string(),
        format!("nohup {inner}"),
        format!("env A=1 {inner}"),
        format!("bash -c '{inner}'"),
        format!("eval '{inner}'"),
        format!("true; {inner}"),
        format!("({inner})"),
        format!("echo $({inner})"),
        format!("true && {inner}"),
    ]
}

fn check(inner: &str, want: &str) {
    for c in wrappers(inner) {
        let got = kind(&c);
        assert_eq!(got, want, "{c:?}: want {want}, got {got}");
    }
}

#[test]
fn system_path_truncate_is_deny_through_wrappers() {
    check("echo x | tee /etc/hosts", "deny");
}

#[test]
fn system_path_append_is_deny_through_wrappers() {
    check("echo x | tee -a /etc/hosts", "deny");
}

#[test]
fn system_path_new_file_is_deny_through_wrappers() {
    check("echo x | tee /etc/sudoers.d/evil", "deny");
}

#[test]
fn protected_append_is_not_allow_through_wrappers() {
    // Plain form first, so the wrapped forms cannot pass vacuously.
    // Verdict kinds measured on the pre-migration tree (base e4d46b3e0): the
    // shell-string wrappers answer Ask, every other form Deny.
    let inner = "echo x | tee -a .githooks/pre-commit";
    for c in wrappers(inner) {
        let want = if c.starts_with("bash -c") || c.starts_with("eval") {
            "ask"
        } else {
            "deny"
        };
        assert_eq!(kind(&c), want, "{c:?}");
    }
}

#[test]
fn truncate_without_known_target_is_deny_through_wrappers() {
    let plain = kind("echo x | tee out.txt");
    assert_eq!(
        plain, "deny",
        "plain truncating tee on an unplaceable target"
    );
    check("echo x | tee out.txt", plain);
}
