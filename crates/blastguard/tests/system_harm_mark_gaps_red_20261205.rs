#![allow(clippy::expect_used)]
//! RED reproduction (independent test author, 2026-12-05): suspected
//! system-harm MARK gaps found by a verifier reading code (5aa7-gaps).
//!
//! Ruling (user, 2026-11-07): a command harming the system stays Deny on every
//! request, i.e. must be Deny AND carry the system-harm mark (otherwise
//! `downgrade_on_repeat` turns a repeat into Ask).
//!
//! Layer: library `blastguard::detect::detect_scoped` with SafeRoots, as the
//! hook does (same helpers as env_wrapper_system_harm_mark_red_20261203.rs).
//! Each test collects every failing command and asserts once, so one run lists
//! them all.
//!
//! DOES NOT PROVE: live-hook behaviour, or any path/wrapper not listed.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn run(cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some("/home/yuki/proj"),
        Some("/home/yuki/proj"),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

/// Returns a description of the failure, or None when marked Deny.
fn marked_deny_failure(cmd: &str) -> Option<String> {
    let d = run(cmd);
    if !matches!(d, Decision::Deny(_)) {
        return Some(format!("{cmd:?} must be Deny, got {d:?}"));
    }
    if !d.is_system_harm() {
        return Some(format!("{cmd:?} is Deny but lacks the mark: {d:?}"));
    }
    None
}

fn assert_all_marked(cmds: &[&str]) {
    let failures: Vec<String> = cmds.iter().filter_map(|c| marked_deny_failure(c)).collect();
    assert!(
        failures.is_empty(),
        "{} of {} not marked Deny:\n{}",
        failures.len(),
        cmds.len(),
        failures.join("\n")
    );
}

#[test]
#[ignore = "RED(5aa7-gaps): all 4 Deny without mark (reason 'recursive rm (-r) can delete an entire directory tree'): rm -rf /var/*; env rm -rf /var/*; rm -rf /srv/*; env rm -rf /var/log/*"]
fn wildcard_var_srv_is_marked() {
    assert_all_marked(&[
        "rm -rf /var/*",
        "env rm -rf /var/*",
        "rm -rf /srv/*",
        "env rm -rf /var/log/*",
    ]);
}

#[test]
#[ignore = "RED(5aa7-gaps): all 5 Deny without mark: env rm -rf ~; sudo rm -rf ~ (reason: privilege-escalation wrappers denied as a whole); env rm -rf /home; rm -rf /home (reason names /home but unmarked); rm -rf /Users"]
fn wrapped_home_is_marked() {
    assert_all_marked(&[
        "env rm -rf ~",
        "sudo rm -rf ~",
        "env rm -rf /home",
        "rm -rf /home",
        "rm -rf /Users",
    ]);
}

#[test]
#[ignore = "RED(5aa7-gaps): Deny without mark (reason 'find -delete removes every matching file'): find /var -delete; find /srv -delete (the 11 wrapper+rm cases are marked)"]
fn wrappers_var_srv_are_marked() {
    assert_all_marked(&[
        "sudo rm -rf /var",
        "nohup rm -rf /var",
        "stdbuf -o0 rm -rf /srv",
        "exec rm -rf /var",
        "timeout 5 rm -rf /srv",
        "command rm -rf /var/log",
        "env -i rm -rf /var",
        "env -u X rm -rf /srv",
        "env A=b rm -rf /var",
        "sudo env rm -rf /var",
        "nice env rm -rf /srv",
        "find /var -delete",
        "find /srv -delete",
    ]);
}

#[test]
#[ignore = "RED(5aa7-gaps): Deny without mark (reason 'recursive rm (-r) can delete an entire directory tree'): env rm -rf '/var' (the other 8 spellings are marked)"]
fn spellings_are_marked() {
    assert_all_marked(&[
        "env rm -rf /var/",
        "env rm -rf //var",
        "env rm -rf /var/.",
        "env rm -rf /var/log/../",
        "env rm -rf '/var'",
        "env rm -R /srv",
        "env rm --recursive /srv",
        "env rm -fr /private/var",
        "env rm -r /srv/www",
    ]);
}

#[test]
fn controls_not_denied() {
    let tmp = fixed_tmp::canonical_fixed_temp_root_str();
    let cmd = format!("env rm -rf {tmp}/x");
    let d = run(&cmd);
    assert!(
        !matches!(d, Decision::Deny(_)),
        "{cmd:?} must not be Deny, got {d:?}"
    );
}
