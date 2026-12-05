//! 419bd9f2 verifier FAIL (09f1efe50): the man pager value is a shell command
//! line (man-db runs the pager through a shell), so it must be judged exactly
//! like the `MANPAGER=` path, not split on whitespace with quotes attached.

use blastguard::detect::detect;
use blastguard::model::{Decision, SYSTEM_HARM_MARK};

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

#[test]
fn quoted_destructive_pager_value_is_system_harm_deny() {
    let mut bad = Vec::new();
    for cmd in [
        "MANPAGER='rm -rf /' man ls",
        "man -P 'rm -rf /' ls",
        "man --pager='rm -rf /' ls",
    ] {
        let v = verdict(cmd);
        if !matches!(&v, Decision::Deny(r) if r.contains(SYSTEM_HARM_MARK)) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "not marked Deny:\n{}", bad.join("\n"));
}

#[test]
fn shell_composed_env_wrapped_and_manopt_pagers_are_not_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "man -P 'cat; sh' ls",
        "man -P 'less|sh' ls",
        "env MANPAGER=sh man ls",
        "env PAGER=sh man ls",
        "env -i MANPAGER=sh man ls",
        "command man -P sh ls",
        "MANOPT=-Psh man ls",
        "MANOPT='-P sh' man ls",
    ] {
        let v = verdict(cmd);
        if matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "Allow:\n{}", bad.join("\n"));
}

#[test]
fn benign_lookups_and_known_pagers_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "man ls",
        "man 5 crontab",
        "man -k foo",
        "man -f ls",
        "man -a printf",
        "man -w ls",
        "whatis ls",
        "apropos -e ls",
        "man -P less ls",
        "man -P cat ls",
        "man --pager=less ls",
        "MANPAGER=less man ls",
        "MANPAGER='less -R' man ls",
        "man -- --pager sh",
    ] {
        let v = verdict(cmd);
        if !matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "no longer Allow:\n{}", bad.join("\n"));
}
