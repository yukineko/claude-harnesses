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
        "echo x; reboot",
        "echo reboot | sh",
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

/// Restrictive controls for the data-only head change: `man` options that run a
/// program (`-P` pager, `--pager`, `-H` browser) must not become Allow.
#[test]
fn man_with_program_running_options_is_not_allow() {
    let mut bad = Vec::new();
    for cmd in ["man --pager=sh shutdown", "man -Psh shutdown"] {
        let v = verdict(cmd);
        if matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "Allow:\n{}", bad.join("\n"));
}

/// RED (not fixed here): `man -P sh shutdown` and `man -H sh shutdown` are Allow.
/// `man` carries an option outside `LOOKUP_SAFE_OPTIONS`, so this change does not
/// take the data-only path for it and the unknown-head tail rule runs exactly as
/// before; that rule reads `sh shutdown` as a script-file run and answers Allow.
/// Observed 2026-12-05 on the reworked branch; not separately run on the parent
/// commit (same code path). A pager/browser option that runs a program must be
/// Ask or Deny: needs its own rule row for `man`.
#[test]
fn man_pager_option_with_separate_program_is_not_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "man -P sh shutdown",
        "man -H sh shutdown",
        "man --pager sh shutdown",
        "man --pag=sh shutdown",
        "man -aPsh shutdown",
        "man --html shutdown",
        "man -P",
        "MANPAGER=sh man shutdown",
        "PAGER=sh man shutdown",
    ] {
        let v = verdict(cmd);
        if matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "Allow:\n{}", bad.join("\n"));
}

/// `echo shutdown` / `man shutdown` were Allow before the host-power-off row,
/// then became Deny: `echo` / `man` were not data-only heads, so the unknown-head
/// rule in `detect.rs` re-read their operands as a command line (and a MARKED
/// tail Deny survives shadow composition). Fixed by classifying the heads, not
/// the words: `readonly::operands_are_data` (echo, printf, and man / whatis /
/// apropos with only allowlisted options). `echo wipefs` was the same
/// pre-existing false positive (Ask) and is Allow now too.
#[test]
fn echo_and_man_of_power_words_stay_allow() {
    let mut bad = Vec::new();
    for cmd in [
        "echo shutdown",
        "echo reboot",
        "man shutdown",
        "man reboot",
        "man -a shutdown",
        "man ls",
        "man -k shutdown",
        "whatis reboot",
        "whatis shutdown",
        "apropos reboot",
        "printf '%s' reboot",
        "echo wipefs",
        "echo mkfs.ext4",
    ] {
        let v = verdict(cmd);
        if !matches!(v, Decision::Allow) {
            bad.push(format!("{cmd:?} -> {v:?}"));
        }
    }
    assert!(bad.is_empty(), "no longer Allow:\n{}", bad.join("\n"));
}
