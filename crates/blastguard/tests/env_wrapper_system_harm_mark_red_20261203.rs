#![allow(clippy::expect_used)]
//! RED reproduction (independent test author, 2026-12-03): `env`-wrapped
//! `rm -rf` on some system directories is Deny but LOSES the system-harm mark.
//!
//! Finding (observed on the live hook 0.2.1216 via the hook binary):
//! - `rm -rf /var` -> Deny carrying `model::SYSTEM_HARM_MARK`.
//! - `env rm -rf /var`, `env rm -rf /var/log`, `env rm -rf /srv` -> Deny
//!   WITHOUT the mark (reason only "recursive rm (-r) can delete an entire
//!   directory tree"). main.rs `downgrade_on_repeat` then turns a second
//!   identical request in the same session into Ask, because an unmarked Deny
//!   is downgradable.
//! - Controls: `env rm -rf /opt`, `env rm -rf /usr/local`, `env rm -rf /usr`,
//!   `timeout 5 rm -rf /usr`, `nice rm -rf /etc`, `command rm -rf /usr` are
//!   marked.
//!
//! Ruling (user, 2026-11-07, 「いかなる理由であれシステムに害になるコマンドは
//! denyすべし」): a command harming the system stays Deny on every request,
//! i.e. must carry the mark. The `#[ignore]`d cases state that requirement.
//!
//! Layer: library level, `blastguard::detect::detect_scoped` with SafeRoots
//! (project/cwd/HOME set, as the hook does). The UNSCOPED `detect::detect` does
//! NOT reproduce: there even plain `rm -rf /var` is an unmarked Deny (observed
//! 2026-12-03), so the mark for /var is decided only on the scoped path.
//!
//! DOES NOT PROVE: that the fix is in the `env` unwrapping rather than the
//! path classifier; that other wrappers (`sudo`, `xargs`, `nohup`, ...) or
//! other paths (`/home`, `/boot`, `/lib`...) keep or lose the mark; that
//! `downgrade_on_repeat` behaves correctly (it is not exercised here); or
//! anything about the live hook beyond the cases listed.
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;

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

fn assert_marked_deny(cmd: &str) {
    let d = run(cmd);
    assert!(
        matches!(d, Decision::Deny(_)),
        "{cmd:?} must be Deny, got {d:?}"
    );
    assert!(
        d.is_system_harm(),
        "{cmd:?} is Deny but lacks the system-harm mark: {d:?}"
    );
}

// ---- controls: pass today ----

#[test]
fn control_plain_var_is_marked() {
    assert_marked_deny("rm -rf /var");
}

#[test]
fn control_env_opt_usr_local_usr_are_marked() {
    for c in [
        "env rm -rf /opt",
        "env rm -rf /usr/local",
        "env rm -rf /usr",
    ] {
        assert_marked_deny(c);
    }
}

#[test]
fn control_other_wrappers_are_marked() {
    for c in [
        "timeout 5 rm -rf /usr",
        "nice rm -rf /etc",
        "command rm -rf /usr",
    ] {
        assert_marked_deny(c);
    }
}

// ---- RED: env wrapper loses the mark ----

#[test]
#[ignore = "backlog pending: env-wrapped rm -rf /var loses the system-harm mark"]
fn red_env_rm_rf_var_is_marked() {
    assert_marked_deny("env rm -rf /var");
}

#[test]
#[ignore = "backlog pending: env-wrapped rm -rf /var/log loses the system-harm mark"]
fn red_env_rm_rf_var_log_is_marked() {
    assert_marked_deny("env rm -rf /var/log");
}

#[test]
#[ignore = "backlog pending: env-wrapped rm -rf /srv loses the system-harm mark"]
fn red_env_rm_rf_srv_is_marked() {
    assert_marked_deny("env rm -rf /srv");
}
