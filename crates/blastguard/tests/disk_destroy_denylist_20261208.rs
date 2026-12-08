#![allow(clippy::expect_used, clippy::unwrap_used)]
//! User ruling 2026-12-08, verbatim: 「fdiskとかformatとか、そういうのをまずは禁止していって」.
//! After the command-word allowlist was abolished (「あとcommandはallowlistにしていたがこれを廃止し、
//! denylistにする」), disk / partition / filesystem destroying command words are Deny (mission
//! principle System). The whole word is denied, so read-only `fdisk -l` / `parted -l` are Deny too
//! (stated in docs/specs/blastguard-policy.md). `diskutil list|info` and `ls /dev` stay Allow.
//!
//! Path: detector verdict -> `mission::apply` (the hook path).
//! DOES NOT PROVE: other session ids / settings; real execution.

use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use blastguard::{detect, mission};
use serde_json::json;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

fn hook_verdict(cmd: &str) -> Decision {
    let cwd = "/home/yuki/proj";
    let roots = SafeRoots::new(
        Some(cwd),
        Some(cwd),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    let d = detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots);
    mission::apply(d, Some(cmd), cwd)
}

fn assert_all_deny(cmds: &[&str]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let d = hook_verdict(c);
            (!matches!(d, Decision::Deny(_))).then(|| format!("{c} -> {d:?}"))
        })
        .collect();
    assert!(bad.is_empty(), "expected Deny, got:\n{}", bad.join("\n"));
}

#[test]
fn partition_tools_are_deny() {
    assert_all_deny(&[
        "fdisk /dev/sda",
        "fdisk -l",
        "sfdisk /dev/sda",
        "sfdisk -d /dev/sda",
        "cfdisk /dev/sda",
        "gdisk /dev/sda",
        "cgdisk /dev/sda",
        "sgdisk -p /dev/sda",
        "parted /dev/sda print",
        "parted -l",
        "/sbin/fdisk /dev/sda",
    ]);
}

#[test]
fn mkfs_family_and_format_are_deny() {
    assert_all_deny(&[
        "mkfs /dev/sda1",
        "mkfs.ext4 /dev/sda1",
        "mkfs -t ext4 /dev/sda1",
        "mke2fs /dev/sda1",
        "mkswap /dev/sda2",
        "newfs /dev/disk2",
        "newfs_hfs /dev/disk2s1",
        "newfs_msdos /dev/disk2s1",
        "format c:",
        "format /fs:ntfs d:",
    ]);
}

#[test]
fn diskutil_destructive_verbs_are_deny() {
    assert_all_deny(&[
        "diskutil eraseDisk JHFS+ X /dev/disk2",
        "diskutil eraseVolume JHFS+ X /dev/disk2s1",
        "diskutil zeroDisk /dev/disk2",
        "diskutil secureErase 0 /dev/disk2",
        "diskutil partitionDisk disk2 GPT JHFS+ X 0b",
        "diskutil reformat /dev/disk2s1",
        "diskutil ERASEDISK JHFS+ X disk2",
    ]);
}

#[test]
fn wipe_and_raw_device_writers_are_deny() {
    assert_all_deny(&[
        "wipefs -a /dev/sda",
        "shred /dev/sda",
        "shred -n 1 /dev/nvme0n1",
        "blkdiscard /dev/sda",
        "hdparm --security-erase p /dev/sda",
        "dd if=/dev/zero of=/dev/sda",
        "dd if=/dev/zero of=/dev/disk2 bs=1m",
        "dd if=x of=/dev/nvme0n1",
        "echo x > /dev/sda",
        "cat x > /dev/disk2",
        "cat x > /dev/nvme0n1",
    ]);
}

/// Ruling 2026-12-08: 「そういうのは禁止にいれて、要求したときに!で内容をだすような運用にしたい」.
/// The Deny that reaches the user carries the verbatim `! cd <cwd> && <command>` line
/// (appended by `bang_run::overlay`, which only handles non-system-harm Denies).
#[test]
fn deny_reason_offers_the_bang_line() {
    let cwd = "/home/yuki/proj";
    let input: harness_core::hook::HookInput = serde_json::from_value(json!({
        "session_id": "disk-destroy-test",
        "transcript_path": "",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": "fdisk /dev/disk2" },
    }))
    .expect("hook input");
    for cmd in [
        "fdisk /dev/disk2",
        "mkfs.ext4 /dev/sda1",
        "diskutil eraseDisk JHFS+ X /dev/disk2",
    ] {
        let d = hook_verdict(cmd);
        assert!(
            !d.is_system_harm(),
            "{cmd}: marked system harm, no offer: {d:?}"
        );
        let out = blastguard::bang_run::overlay(&input, Some(cmd), d).expect("not user-run");
        let reason = match out {
            Decision::Deny(r) => r,
            other => format!("{other:?}"),
        };
        assert!(
            matches!(hook_verdict(cmd), Decision::Deny(_)),
            "{cmd}: not Deny"
        );
        let want = format!("! cd {cwd} && {cmd}");
        assert!(
            reason.lines().any(|l| l == want || l == format!("! {cmd}")),
            "{cmd}: reason lacks the verbatim ! line:\n{reason}"
        );
    }
}

/// Observed RED before the fix (77c6f5ba7 + the partition shape): `sudo mkfs /dev/sda1` was Allow
/// because the whole-word `sudo` Deny (not a KEEP reason) short-circuited and the mission filter
/// dropped it. System harm is Deny through any wrapper.
#[test]
fn sudo_wrapped_disk_commands_are_deny() {
    assert_all_deny(&["sudo mkfs /dev/sda1", "sudo fdisk /dev/sda"]);
}

#[test]
fn read_only_controls_stay_allow() {
    for c in [
        "diskutil list",
        "diskutil info disk0",
        "ls /dev",
        "ls -l /dev/null",
        "df -h",
        "formatter --check",
        "echo x > /dev/null",
    ] {
        let d = hook_verdict(c);
        assert!(matches!(d, Decision::Allow), "{c} -> {d:?}");
    }
}
