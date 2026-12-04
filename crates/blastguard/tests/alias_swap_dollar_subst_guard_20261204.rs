#![allow(clippy::expect_used)]
//! Guard (2026-12-04): alias swap hides a `$(...)` in a later line.
//! Observed zsh: line 1 `alias sed='echo "'`, line 2
//! `sed 's(x$(id)(y(' #"` executes `$(id)` (the alias opens a `"` that
//! swallows the real quote, so the `#` is inside the string). Any alias
//! definition in the command must never be Allow.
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

#[test]
fn alias_swap_with_dollar_subst_is_not_allow() {
    let cmd = "alias sed='echo \"'\nsed 's(x$(id)(y(' #\"";
    let d = scoped(cmd);
    assert!(
        !matches!(d, Decision::Allow) && d.clone().hardened().is_deny(),
        "expected Deny, got {d:?} for {cmd:?}"
    );
}
