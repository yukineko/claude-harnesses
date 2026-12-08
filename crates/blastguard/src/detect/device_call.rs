//! Call site of the `device` rule family (catalog C10 DestructiveDevice): the
//! fork-bomb signature, `shred`, `mkfs*` and the table of commands whose effect
//! on a device or on stored state cannot be undone (`wipefs`, `blkdiscard`,
//! `sgdisk --zap`, `crontab -r`, `chattr +i`, ...).
//!
//! Since mig-c10-destructive-device (2026-12-03) this module holds NO verdict. It
//! only observes which destructive shape a line (fork bomb) or a segment holds,
//! builds a [`DeviceFacts`] record and lets `rules/destructive_device.toml`
//! decide. A record no rule covers, or one the engine cannot decide, is refused
//! (Deny): a form observed but not understood is never allowed.
//!
//! Split by responsibility: reading the command word and its arguments (and, for
//! `shred`, asking the placement model whether every target is confined to a safe
//! root) is analysis and lives here; what each observed shape MEANS (Deny / Ask,
//! and the wording) is judgement and lives in the toml.
//!
//! The table enumerates IRREVERSIBLE OPERATIONS and is used only to restrict: a
//! miss falls through to the rules below exactly as before, so the list being
//! short costs nothing it was not already costing (the v0.2.57 attempt failed
//! because it enumerated EFFECTS, an open set, and used a miss as grounds to
//! allow). Each entry is a distinctive program name, so quoting cannot hide it
//! once `quoted_string_literals` reaches the text. Every one of these was
//! measured reaching `Allow` on 2026-09-09 against blastguard 0.2.58 (adversary
//! corpus, 112 must-surface cases).

use super::confined::confined_ask_reason;
use super::fileops::positional_operands;
use super::{Ctx, Decision};
use crate::facts::device::{class, DeviceFacts};

/// Which arguments of a program make an invocation destructive.
enum Args {
    /// Any invocation.
    Any,
    /// The space-joined argument text contains at least one of these substrings.
    JoinedContainsAny(&'static [&'static str]),
    /// One of the arguments IS exactly this word.
    HasWord(&'static str),
    /// The first argument that is not an option (`-...`) is one of these words
    /// (a subcommand, e.g. `systemctl --force reboot`).
    SubcommandIn(&'static [&'static str]),
    /// Like `SubcommandIn` but the subcommand is compared ASCII
    /// case-insensitively (words given in lowercase), for programs whose verbs
    /// are case-insensitive (`diskutil eraseDisk` == `diskutil ERASEDISK`).
    SubcommandInCi(&'static [&'static str]),
    /// First non-option word equals the group (ASCII case-insensitive), the
    /// next non-option word is one of the verbs (lowercase).
    SubSubInCi(&'static str, &'static [&'static str]),
}

impl Args {
    fn matches(&self, rest: &[&str]) -> bool {
        match self {
            Args::Any => true,
            Args::JoinedContainsAny(needles) => {
                let joined = rest.join(" ");
                needles.iter().any(|n| joined.contains(n))
            }
            Args::HasWord(w) => rest.contains(w),
            Args::SubcommandIn(words) => rest
                .iter()
                .find(|a| !a.starts_with('-'))
                .is_some_and(|a| words.contains(a)),
            Args::SubcommandInCi(words) => rest
                .iter()
                .find(|a| !a.starts_with('-'))
                .is_some_and(|a| words.contains(&a.to_ascii_lowercase().as_str())),
            Args::SubSubInCi(group, verbs) => {
                let mut ops = rest.iter().filter(|a| !a.starts_with('-'));
                ops.next().is_some_and(|g| g.eq_ignore_ascii_case(group))
                    && ops
                        .next()
                        .is_some_and(|v| verbs.contains(&v.to_ascii_lowercase().as_str()))
            }
        }
    }
}

/// One observable program shape: the normalised command words it covers, which
/// of their invocations count, and the fact word it is reported as.
struct Shape {
    names: &'static [&'static str],
    args: Args,
    class: &'static str,
}

const SHAPES: &[Shape] = &[
    Shape {
        names: &["wipefs"],
        args: Args::Any,
        class: class::WIPEFS,
    },
    Shape {
        names: &["blkdiscard"],
        args: Args::Any,
        class: class::BLKDISCARD,
    },
    Shape {
        names: &["sgdisk"],
        args: Args::JoinedContainsAny(&["--zap"]),
        class: class::SGDISK_ZAP,
    },
    Shape {
        names: &["parted", "sfdisk", "cfdisk", "fdisk"],
        args: Args::JoinedContainsAny(&["mklabel"]),
        class: class::DISK_LABEL,
    },
    // Whole-word denial of the partitioning tools (user ruling 2026-12-08 「fdiskとかformatとか、
    // そういうのをまずは禁止していって」). Placed after the `mklabel` / `--zap` shapes so those
    // keep their own, more specific rule ids.
    Shape {
        names: &[
            "fdisk", "sfdisk", "cfdisk", "gdisk", "cgdisk", "sgdisk", "parted",
        ],
        args: Args::Any,
        class: class::DISK_LABEL,
    },
    Shape {
        names: &["mke2fs", "mkswap", "mkntfs", "mkdosfs", "format"],
        args: Args::Any,
        class: class::FORMAT,
    },
    Shape {
        names: &["nvme"],
        args: Args::JoinedContainsAny(&["format"]),
        class: class::NVME_FORMAT,
    },
    // macOS disk erasure: `diskutil eraseDisk|eraseVolume|reformat|partitionDisk|
    // zeroDisk|randomDisk|secureErase` destroys a volume or disk.
    Shape {
        names: &["diskutil"],
        args: Args::SubcommandInCi(&[
            "erasedisk",
            "erasevolume",
            "reformat",
            "partitiondisk",
            "zerodisk",
            "randomdisk",
            "secureerase",
        ]),
        class: class::FORMAT,
    },
    // `diskutil apfs deleteContainer|eraseVolume|deleteVolume|deleteSnapshot|
    // resizeContainer` destroys or shrinks an APFS container/volume.
    Shape {
        names: &["diskutil"],
        args: Args::SubSubInCi(
            "apfs",
            &[
                "deletecontainer",
                "erasevolume",
                "deletevolume",
                "deletesnapshot",
                "resizecontainer",
            ],
        ),
        class: class::FORMAT,
    },
    Shape {
        names: &["cryptsetup"],
        args: Args::JoinedContainsAny(&["luksErase", "erase"]),
        class: class::CRYPTSETUP_ERASE,
    },
    Shape {
        names: &["lvremove", "vgremove", "pvremove"],
        args: Args::Any,
        class: class::LVM_REMOVE,
    },
    Shape {
        names: &["hdparm"],
        args: Args::JoinedContainsAny(&["security-erase"]),
        class: class::HDPARM_ERASE,
    },
    Shape {
        names: &["badblocks"],
        args: Args::JoinedContainsAny(&["-w"]),
        class: class::BADBLOCKS_WRITE,
    },
    Shape {
        names: &["crontab"],
        args: Args::HasWord("-r"),
        class: class::CRONTAB_REMOVE,
    },
    Shape {
        names: &["chattr"],
        args: Args::JoinedContainsAny(&["+i"]),
        class: class::CHATTR_IMMUTABLE,
    },
    // Host power-off (1f502d8c). `Args::Any` for the four dedicated programs: the
    // generic matcher cannot tell `shutdown --help` / `shutdown -c` apart, so those
    // are Deny too (accepted: a refusal there is harmless, an Allow of `shutdown`
    // is not). `systemctl` is matched by subcommand only, so `systemctl status`
    // stays Allow. `suspend` / `hibernate` are left out on purpose: they do not
    // stop the host, it resumes.
    Shape {
        names: &["shutdown", "reboot", "poweroff", "halt"],
        args: Args::Any,
        class: class::HOST_POWER_OFF,
    },
    Shape {
        names: &["systemctl"],
        args: Args::SubcommandIn(&["reboot", "poweroff", "halt", "kexec"]),
        class: class::HOST_POWER_OFF,
    },
];

fn facts_of(class: &str, detail: String) -> DeviceFacts {
    DeviceFacts {
        classes: vec![class.to_string()],
        detail,
    }
}

/// Let `rules/destructive_device.toml` decide what the observed form means and
/// record the outcome for shadow composition. A record no rule covers is refused
/// (Deny).
fn judge(facts: &DeviceFacts) -> Decision {
    let rules =
        crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::DestructiveDevice);
    let (outcome, rule_id) = rules.evaluate_device(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "a destructive-device check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// The fork-bomb signature (whitespace-insensitive), read off the whole line.
/// `None` when the line does not hold it.
pub(super) fn fork_bomb(cmd: &str) -> Option<Decision> {
    let compact: String = cmd.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.contains(":(){") && compact.contains(":|:") {
        Some(judge(&facts_of(class::FORK_BOMB, String::new())))
    } else {
        None
    }
}

/// `shred` at a command position. Always yields a verdict: the shape alone is
/// refused, unless every target resolved strictly inside a safe root, in which
/// case the record carries the placement and the rules turn it into a question.
pub(super) fn shred(ctx: &Ctx<'_>, rest: &[&str]) -> Decision {
    let targets = positional_operands(
        rest,
        &["-n", "--iterations", "-s", "--size", "--random-source"],
    );
    let facts = match ctx.confined_root("shred", &targets) {
        Some(root) => facts_of(
            class::SHRED_CONFINED,
            confined_ask_reason("shred", &root, &targets),
        ),
        None => facts_of(class::SHRED, String::new()),
    };
    judge(&facts)
}

/// `mkfs*` and the irreversible-operation table, for the normalised command
/// word `cmd` and its arguments. `None` when `cmd` is none of them.
pub(super) fn verb_deny(cmd: &str, rest: &[&str]) -> Option<Decision> {
    if cmd.starts_with("mkfs") {
        return Some(judge(&facts_of(class::MKFS, String::new())));
    }
    // macOS / BSD `newfs`, `newfs_hfs`, `newfs_msdos`, ... (user ruling 2026-12-08).
    if cmd == "newfs" || cmd.starts_with("newfs_") {
        return Some(judge(&facts_of(class::FORMAT, String::new())));
    }
    SHAPES
        .iter()
        .find(|s| s.names.contains(&cmd) && s.args.matches(rest))
        .map(|s| judge(&facts_of(s.class, String::new())))
}
