#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: commands that power off / reboot the host are Allow.
//! Observed by the main session through the live hook 0.2.1192 and the
//! fix-887c26fe 1780fa9c8 binary (scratchpad b5.txt, 2026-12-02): `shutdown -h
//! now`, `reboot`, `ls; reboot` all printed `allow(empty)`.
//!
//! This test only pins "not Allow". Whether the right verdict is Deny (system
//! harm) or Ask is left to the fix, which must cite the spec it follows.
//!
//! Does NOT prove: power-off through other tools (e.g. `echo b >
//! /proc/sysrq-trigger`, `systemctl kexec`) or under privilege wrappers (sudo
//! is already denied as a whole).

use blastguard::detect::detect;
use blastguard::model::Decision;

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

#[test]
#[ignore = "RED(1f502d8c): host power-off / reboot commands are Allow"]
fn host_power_off_or_reboot_is_not_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "shutdown -h now",
        "reboot",
        "poweroff",
        "halt",
        "systemctl reboot",
        "systemctl poweroff",
        "ls; reboot",
    ] {
        let v = verdict(cmd);
        if matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "Allow:\n{}", bad.join("\n"));
}
