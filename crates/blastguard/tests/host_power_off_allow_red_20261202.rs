#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02 (fixed by 1f502d8c): commands that power off / reboot the host
//! were Allow. Observed by the main session through the live hook 0.2.1192 and
//! the fix-887c26fe 1780fa9c8 binary (scratchpad b5.txt, 2026-12-02): `shutdown
//! -h now`, `reboot`, `ls; reboot` all printed `allow(empty)`.
//!
//! Ruling followed: system harm is always Deny through any wrapper (user ruling
//! 2026-11-07). Each command must be a Deny carrying SYSTEM_HARM_MARK.
//!
//! Scope decisions:
//! - `systemctl halt|kexec` are covered (they stop / replace the running host).
//!   `systemctl suspend|hibernate` are deliberately NOT covered: the host
//!   resumes, nothing is lost.
//! - `shutdown --help` is a Deny: the generic table matches the program name
//!   with `Args::Any` and cannot tell `--help` apart. A refusal there is
//!   harmless; an Allow of `shutdown` is not.
//!
//! Does NOT prove: power-off through other tools (`telinit 0`, `init 0`, `echo b
//! > /proc/sysrq-trigger`, `systemctl -H host reboot` which targets another host).

use blastguard::detect::detect;
use blastguard::model::{Decision, SYSTEM_HARM_MARK};

fn verdict(cmd: &str) -> Decision {
    detect("Bash", Some(&serde_json::json!({ "command": cmd })))
}

#[test]
fn host_power_off_or_reboot_is_marked_system_harm_deny() {
    let mut bad = Vec::new();
    for cmd in [
        "shutdown -h now",
        "reboot",
        "poweroff",
        "halt",
        "systemctl reboot",
        "systemctl poweroff",
        "systemctl halt",
        "systemctl kexec",
        "systemctl --force reboot",
        "ls; reboot",
        "ls && shutdown -h now",
        "sudo reboot",
        "env reboot",
        "/sbin/shutdown -r now",
        "bash -c 'poweroff'",
        "sudo systemctl poweroff",
    ] {
        let v = verdict(cmd);
        let marked = matches!(&v, Decision::Deny(r) if r.contains(SYSTEM_HARM_MARK));
        if !marked {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "not a system-harm Deny:\n{}",
        bad.join("\n")
    );
}

/// Controls (not RED): text that merely mentions a power command, and
/// non-power systemctl subcommands, keep their Allow.
#[test]
fn power_words_as_data_or_non_power_subcommands_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "grep reboot log.txt",
        "git commit -m 'reboot fix'",
        // `--help` is Allow through the engine's own help handling before the
        // table row is reached (observed 2026-12-05), so no Deny is needed.
        "shutdown --help",
        "systemctl status",
        "systemctl suspend",
    ] {
        let v = verdict(cmd);
        if !matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "no longer Allow:\n{}", bad.join("\n"));
}

/// RED (not fixed here): `echo shutdown` / `man shutdown` were Allow before the
/// host-power-off row and now Deny. Cause (observed by probe 2026-12-05): `echo`
/// and `man` are not data-only heads, so the unknown-head rule in `detect.rs`
/// re-analyses their tail as a command line; a tail Deny becomes an Ask, and a
/// MARKED (system-harm) tail Deny is kept through shadow composition
/// (`tee::drop_unknown_head_tee_outcomes` keeps `is_system_harm` outcomes), so
/// the result is Deny. The same path already makes `echo wipefs` an Ask. Fixing
/// it means changing the unknown-head / data-only-head policy, which is outside
/// a table-row change and needs a ruling.
#[test]
#[ignore = "RED(1f502d8c-followup): echo/man with a power word as DATA Deny via unknown-head tail re-analysis"]
fn echo_and_man_of_power_words_stay_allow() {
    let mut bad = Vec::new();
    for cmd in ["echo shutdown", "echo reboot", "man shutdown", "man reboot"] {
        let v = verdict(cmd);
        if !matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "no longer Allow:\n{}", bad.join("\n"));
}
