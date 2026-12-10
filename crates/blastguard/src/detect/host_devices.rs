//! Which block devices hold the OS of THIS host (user rulings 2026-12-10, device tiers).
//!
//! Destroying a device that holds the OS is an absolute Deny; destroying any other
//! determined device is a careful Deny (the user decides through the `!` line). The
//! split is read at RUNTIME from the host, not from a name list:
//!
//! * `/proc/self/mounts`: a `/dev/...` source mounted at `/`, `/boot`, `/boot/efi` or `/home`;
//! * `/proc/swaps`: an active swap device;
//! * `/sys/block`: partition -> parent whole disk (`/sys/block/<disk>/<part>`), and the
//!   `slaves` of a stacked device (device mapper / RAID), so an LVM root resolves to the
//!   disks under it.
//!
//! The classifier [`classify`] is pure (parsed facts in, [`Tier`] out) so it is testable
//! without a host. [`snapshot`] does the IO through `harness_core::boundary`, and any
//! failure to observe is [`Determination::Undetermined`]: the caller resolves that to the
//! restrictive side (absolute Deny), never to "not the OS".
//!
//! DOES NOT PROVE: stacking beyond `slaves` links, btrfs / zfs multi-device pools whose mount
//! source is a single member, bind mounts. A device the tables do not mention is
//! [`Tier::Undetermined`] (restrictive), not [`Tier::NonOs`].

use harness_core::boundary;
use harness_core::verdict::Determination;
use std::path::Path;

/// Mount points whose backing device counts as holding the OS.
pub const OS_MOUNT_POINTS: &[&str] = &["/", "/boot", "/boot/efi", "/home"];

/// One whole disk of `/sys/block` with its partitions and the devices it is stacked on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub name: String,
    pub parts: Vec<String>,
    pub slaves: Vec<String>,
}

/// What the host tables say, already parsed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostFacts {
    /// Base names (`sdd1`, `dm-0`) of the devices mounted at an OS mount point or used as swap.
    pub os_devices: Vec<String>,
    /// An OS mount / swap whose `/dev/...` source could not be resolved to a device name:
    /// which device that is cannot be said, so no device can be called "not the OS".
    pub unresolved_os_source: Option<String>,
    pub disks: Vec<Disk>,
}

/// The verdict on one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tier {
    /// Holds the OS (or is the parent disk / a member of one that does).
    Os(String),
    /// Determined, and not the OS.
    NonOs,
    /// Could not be placed. Resolves to the restrictive side.
    Undetermined(String),
}

/// `/dev/...` sources of the OS mounts and of active swaps, as written in the tables.
/// Pure. Mount point escapes (`\040`) are irrelevant for the fixed OS mount points.
pub fn os_sources(mounts: &str, swaps: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in mounts.lines() {
        let mut f = line.split_whitespace();
        let (Some(src), Some(point)) = (f.next(), f.next()) else {
            continue;
        };
        if src.starts_with("/dev/") && OS_MOUNT_POINTS.contains(&point) {
            out.push(src.to_string());
        }
    }
    for line in swaps.lines().skip(1) {
        if let Some(src) = line.split_whitespace().next() {
            if src.starts_with("/dev/") {
                out.push(src.to_string());
            }
        }
    }
    out
}

fn parent_of<'a>(name: &str, facts: &'a HostFacts) -> Option<&'a Disk> {
    facts
        .disks
        .iter()
        .find(|d| d.name == name || d.parts.iter().any(|p| p == name))
}

/// Every device name that counts as the OS: the sources, their parent disks, and (transitively)
/// the devices they are stacked on together with those devices' parent disks.
fn os_nodes(facts: &HostFacts) -> Vec<String> {
    let mut nodes: Vec<String> = Vec::new();
    let mut work: Vec<String> = facts.os_devices.clone();
    while let Some(n) = work.pop() {
        if nodes.contains(&n) {
            continue;
        }
        nodes.push(n.clone());
        if let Some(d) = parent_of(&n, facts) {
            work.push(d.name.clone());
            // a stacked device lists what it is built on under its own disk entry
            work.extend(d.slaves.iter().cloned());
        }
    }
    nodes
}

/// Classify the device `name` (a base name such as `sdd`, `sdd1`, `dm-0`). Pure.
pub fn classify(name: &str, facts: &HostFacts) -> Tier {
    if let Some(src) = &facts.unresolved_os_source {
        return Tier::Undetermined(format!(
            "the OS mount source {src} could not be resolved to a device, so which device holds the OS is unknown"
        ));
    }
    if parent_of(name, facts).is_none() && !facts.os_devices.iter().any(|d| d == name) {
        return Tier::Undetermined(format!(
            "/dev/{name} is not listed under /sys/block, so it cannot be placed"
        ));
    }
    if os_nodes(facts).iter().any(|n| n == name) {
        return Tier::Os(format!(
            "/dev/{name} holds the OS (a partition mounted at one of {OS_MOUNT_POINTS:?}, an active swap, or the whole disk / stack under one)"
        ));
    }
    Tier::NonOs
}

fn base_name(p: &Path) -> Option<String> {
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

/// Read the host tables. `Undetermined` when any of them cannot be observed.
pub fn snapshot() -> Determination<HostFacts> {
    let mounts = match boundary::read_to_string(Path::new("/proc/self/mounts")) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => {
            return Determination::undetermined(
                "/proc/self/mounts does not exist (non-Linux host?)",
            )
        }
        Determination::Undetermined(_) => {
            return Determination::undetermined("/proc/self/mounts could not be read")
        }
    };
    let swaps = match boundary::read_to_string(Path::new("/proc/swaps")) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => {
            return Determination::undetermined("/proc/swaps does not exist")
        }
        Determination::Undetermined(_) => {
            return Determination::undetermined("/proc/swaps could not be read")
        }
    };
    let entries = match boundary::read_dir_entries(Path::new("/sys/block")) {
        Determination::Known(v) if !v.is_empty() => v,
        Determination::Known(_) => {
            return Determination::undetermined("/sys/block is empty or missing")
        }
        Determination::Undetermined(_) => {
            return Determination::undetermined("/sys/block could not be listed")
        }
    };
    let mut disks = Vec::new();
    for entry in entries {
        let Some(name) = base_name(&entry) else {
            continue;
        };
        let inner = match boundary::read_dir_entries(&entry) {
            Determination::Known(v) => v,
            Determination::Undetermined(_) => {
                return Determination::undetermined(format!(
                    "/sys/block/{name} could not be listed"
                ))
            }
        };
        let parts = inner
            .iter()
            .filter(|p| p.join("partition").exists())
            .filter_map(|p| base_name(p))
            .collect();
        let slaves = match boundary::read_dir_entries_checked(&entry.join("slaves")) {
            Determination::Known(Some(v)) => v.iter().filter_map(|p| base_name(p)).collect(),
            Determination::Known(None) => Vec::new(),
            Determination::Undetermined(_) => {
                return Determination::undetermined(format!(
                    "/sys/block/{name}/slaves could not be listed"
                ))
            }
        };
        disks.push(Disk {
            name,
            parts,
            slaves,
        });
    }
    let mut facts = HostFacts {
        os_devices: Vec::new(),
        unresolved_os_source: None,
        disks,
    };
    for src in os_sources(&mounts, &swaps) {
        match std::fs::canonicalize(&src)
            .ok()
            .as_deref()
            .and_then(base_name)
        {
            Some(n) => facts.os_devices.push(n),
            None => {
                facts.unresolved_os_source = Some(src);
            }
        }
    }
    Determination::known(facts)
}
