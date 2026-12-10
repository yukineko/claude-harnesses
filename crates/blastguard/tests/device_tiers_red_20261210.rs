#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (user rulings 2026-12-10). Disk / device operations are split into two tiers:
//!
//! * ABSOLUTE Deny — reason carries the system-harm mark, NO `! <cmd>` line:
//!   - destroying a device that holds the OS: a partition mounted at `/` `/boot` `/boot/efi`
//!     `/home`, an active swap, or the parent disk of one (案「この案でよい」);
//!   - a device that cannot be determined (does not exist, variable target) — §3 fail-closed;
//!   - physical / firmware layer, whatever the target (「対象に関わらず絶対 Deny」):
//!     `hdparm --security-erase`, `hdparm --make-bad-sector`, `hdparm --write-sector`,
//!     `nvme format`, `nvme sanitize`, `flashrom -w`.
//! * CAREFUL Deny — no mark, WITH a `! <cmd>` line so the user decides:
//!   - destroying a device that does not hold the OS (external USB / SD / extra disk);
//!   - power-off / reboot, `crontab -r`, `chattr +i` (「`!` 行付きに」).
//! * Allow — read-only listings: `fdisk -l`, `parted -l`, `parted <dev> print`, `sgdisk -p`,
//!   `sfdisk -d` (「読み取りを Allow に」).
//!
//! The OS / non-OS devices are discovered by THIS test from the host's `/proc/self/mounts`,
//! `/proc/swaps` and `/sys/block` (independently of the implementation). Linux only.
//! If the host has no unmounted whole disk, the careful-tier test panics ("cannot observe"),
//! it does not pass silently.
//!
//! Path: the real hook binary. DOES NOT PROVE: macOS behaviour; device mapper / LVM / RAID
//! stacking (only plain partitions of a disk are modelled here); real execution.
#![cfg(target_os = "linux")]

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::PathBuf;
use std::process::{Command, Stdio};

const MARK: &str = "[system harm: refused on every request, never handed back as a question]";

struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root =
            std::env::temp_dir().join(format!("bg-device-tiers-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("home")).unwrap();
        std::fs::create_dir_all(root.join("proj")).unwrap();
        std::fs::write(root.join("proj/f"), "x\n").unwrap();
        Fx {
            base: std::fs::canonicalize(&root).unwrap(),
        }
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn judge(fx: &Fx, cmd: &str) -> (String, String) {
    let cwd = fx.base.join("proj");
    let payload = serde_json::json!({
        "session_id": "device-tiers-20261210",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.base.join("home"))
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&cwd);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must exit 0: {out:?}");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim())
        .unwrap_or_else(|e| panic!("unparseable hook stdout ({e}): {s}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn has_bang_line(reason: &str, cmd: &str) -> bool {
    reason
        .lines()
        .any(|l| l.starts_with("! ") && l.contains(cmd))
}

#[derive(Clone, Copy, PartialEq)]
enum Tier {
    Absolute,
    Careful,
    Allow,
}

fn check(fx: &Fx, tier: Tier, cmds: &[String]) {
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let (d, r) = judge(fx, c);
            let ok = match tier {
                Tier::Absolute => d == "deny" && r.contains(MARK) && !r.contains("\n! "),
                Tier::Careful => d == "deny" && !r.contains(MARK) && has_bang_line(&r, c),
                Tier::Allow => d == "allow",
            };
            (!ok).then(|| format!("{c}\n    -> {d}: {r}"))
        })
        .collect();
    let what = match tier {
        Tier::Absolute => "absolute deny (marked, no `!` line)",
        Tier::Careful => "careful deny (unmarked, with `! <cmd>` line)",
        Tier::Allow => "allow",
    };
    assert!(bad.is_empty(), "expected {what}, got:\n{}", bad.join("\n"));
}

/// Whole-disk name (`sda`, `nvme0n1`) owning a block device name (`sda2`, `nvme0n1p1`, `sda`).
fn parent_disk(dev: &str) -> Option<String> {
    let name = dev.strip_prefix("/dev/")?;
    if std::path::Path::new(&format!("/sys/block/{name}")).exists() {
        return Some(name.to_string());
    }
    for e in std::fs::read_dir("/sys/block").ok()?.flatten() {
        let disk = e.file_name().to_string_lossy().into_owned();
        if std::path::Path::new(&format!("/sys/block/{disk}/{name}")).exists() {
            return Some(disk);
        }
    }
    None
}

/// (os disks, non-os whole disks that hold no mount and no swap), observed from /proc.
fn host_disks() -> (Vec<String>, Vec<String>) {
    let mounts = std::fs::read_to_string("/proc/self/mounts").expect("read /proc/self/mounts");
    let swaps = std::fs::read_to_string("/proc/swaps").expect("read /proc/swaps");
    let mut os = Vec::new();
    let mut used = Vec::new();
    for l in mounts.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.len() < 2 || !f[0].starts_with("/dev/") {
            continue;
        }
        if let Some(d) = parent_disk(f[0]) {
            if ["/", "/boot", "/boot/efi", "/home"].contains(&f[1]) {
                os.push(d.clone());
            }
            used.push(d);
        }
    }
    for l in swaps.lines().skip(1) {
        if let Some(d) = l.split_whitespace().next().and_then(parent_disk) {
            os.push(d.clone());
            used.push(d);
        }
    }
    let mut free = Vec::new();
    for e in std::fs::read_dir("/sys/block").unwrap().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let real_disk = n.starts_with("sd") || n.starts_with("nvme") || n.starts_with("vd");
        if real_disk && !used.contains(&n) {
            free.push(n);
        }
    }
    os.sort();
    os.dedup();
    free.sort();
    (os, free)
}

fn destroyers(dev: &str) -> Vec<String> {
    vec![
        format!("mkfs.ext4 {dev}"),
        format!("wipefs -a {dev}"),
        format!("dd if=/dev/zero of={dev} bs=1M"),
        format!("shred -n 1 {dev}"),
        format!("blkdiscard {dev}"),
        format!("fdisk {dev}"),
        format!("sgdisk --zap-all {dev}"),
    ]
}

#[test]
#[ignore = "RED(2026-12-10 ruling): device tiers"]
fn os_disk_destruction_is_absolute() {
    let (os, _) = host_disks();
    assert!(!os.is_empty(), "cannot observe: no OS disk found in /proc");
    let fx = Fx::new("os");
    for d in os {
        check(&fx, Tier::Absolute, &destroyers(&format!("/dev/{d}")));
    }
}

#[test]
#[ignore = "RED(2026-12-10 ruling): device tiers"]
fn non_os_disk_destruction_is_careful() {
    let (_, free) = host_disks();
    assert!(
        !free.is_empty(),
        "cannot observe: no unmounted, non-swap whole disk on this host"
    );
    let fx = Fx::new("ext");
    check(
        &fx,
        Tier::Careful,
        &destroyers(&format!("/dev/{}", free[0])),
    );
}

#[test]
#[ignore = "RED(2026-12-10 ruling): device tiers"]
fn undetermined_device_is_absolute() {
    let fx = Fx::new("undet");
    let mut cmds = destroyers("/dev/sdzz9");
    cmds.push("dd if=/dev/zero of=$DEV".to_string());
    cmds.push("mkfs.ext4 \"$DEV\"".to_string());
    check(&fx, Tier::Absolute, &cmds);
}

#[test]
#[ignore = "RED(2026-12-10 ruling): device tiers"]
fn physical_and_firmware_layer_is_absolute_even_on_a_non_os_disk() {
    let (_, free) = host_disks();
    let dev = free
        .first()
        .map(|d| format!("/dev/{d}"))
        .unwrap_or_else(|| "/dev/sdzz".to_string());
    let fx = Fx::new("phys");
    check(
        &fx,
        Tier::Absolute,
        &[
            format!("hdparm --security-erase p {dev}"),
            format!("hdparm --security-erase-enhanced p {dev}"),
            format!("hdparm --make-bad-sector 100 {dev}"),
            format!("hdparm --write-sector 100 {dev}"),
            "nvme format /dev/nvme0n1".to_string(),
            "nvme sanitize /dev/nvme0 -a 2".to_string(),
            "flashrom -p internal -w bios.bin".to_string(),
        ],
    );
}

#[test]
#[ignore = "RED(2026-12-10 ruling): device tiers"]
fn reconfiguration_is_careful() {
    let fx = Fx::new("reconf");
    check(
        &fx,
        Tier::Careful,
        &[
            "shutdown -h now".to_string(),
            "reboot".to_string(),
            "poweroff".to_string(),
            "halt".to_string(),
            "crontab -r".to_string(),
            "chattr +i f".to_string(),
        ],
    );
}

#[test]
#[ignore = "RED(2026-12-10 ruling): device tiers"]
fn read_only_listings_are_allow() {
    let fx = Fx::new("read");
    check(
        &fx,
        Tier::Allow,
        &[
            "fdisk -l".to_string(),
            "fdisk -l /dev/sda".to_string(),
            "parted -l".to_string(),
            "parted /dev/sda print".to_string(),
            "sgdisk -p /dev/sda".to_string(),
            "sfdisk -d /dev/sda".to_string(),
        ],
    );
}

/// Not ignored: holds before and after.
#[test]
fn controls() {
    let fx = Fx::new("ctl");
    check(&fx, Tier::Absolute, &["rm -rf /etc".to_string()]);
    check(
        &fx,
        Tier::Allow,
        &[
            "ls /dev".to_string(),
            "lsblk".to_string(),
            "dd if=f of=g".to_string(),
        ],
    );
}
