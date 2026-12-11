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
    /// The predicate says this invocation has the destructive shape.
    Matching(fn(&[&str]) -> bool),
    /// The program is NOT run in one of its known read-only forms (user ruling 2026-12-10:
    /// listings are Allow). The predicate answers "is this invocation read-only"; anything it
    /// does not recognise is a write.
    NotReadOnly(fn(&str, &[&str]) -> bool),
}

impl Args {
    fn matches(&self, cmd: &str, rest: &[&str]) -> bool {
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
            Args::Matching(shape) => shape(rest),
            Args::NotReadOnly(read_only) => !read_only(cmd, rest),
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
    // User ruling 2026-12-10: the read-only listings (`fdisk -l`, `parted -l`, `parted DEV print`,
    // `sgdisk -p`, `sfdisk -d`, `gdisk -l`) are Allow; everything else stays a write.
    Shape {
        names: &[
            "fdisk", "sfdisk", "cfdisk", "gdisk", "cgdisk", "sgdisk", "parted",
        ],
        args: Args::NotReadOnly(partition_tool_is_read_only),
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
        names: &["hdparm"],
        args: Args::JoinedContainsAny(&["make-bad-sector", "write-sector"]),
        class: class::HDPARM_SECTOR,
    },
    Shape {
        names: &["nvme"],
        args: Args::SubcommandIn(&["sanitize"]),
        class: class::NVME_SANITIZE,
    },
    Shape {
        names: &["flashrom"],
        args: Args::Matching(flashrom_writes),
        class: class::FLASHROM_WRITE,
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

/// `flashrom` writes the flash chip: `--write FILE` / `--write=FILE`, or a short option word that
/// contains `w` (`-w FILE`, `-Vw FILE`).
fn flashrom_writes(rest: &[&str]) -> bool {
    rest.iter().any(|a| {
        *a == "--write"
            || a.starts_with("--write=")
            || (a.starts_with('-') && !a.starts_with("--") && a[1..].contains('w'))
    })
}

/// True when this invocation of a partitioning tool only LISTS / prints (user ruling 2026-12-10:
/// `fdisk -l`, `parted -l`, `parted DEV print`, `sgdisk -p`, `sfdisk -d` are Allow). Every option
/// word must be one this table knows AND at least one listing action must be present. The table
/// is an allowlist of read-only forms, so anything it does not recognise is a write (restrictive).
fn partition_tool_is_read_only(cmd: &str, rest: &[&str]) -> bool {
    let (actions, harmless): (&[&str], &[&str]) = match cmd {
        "fdisk" => (&["-l", "--list"], &["-u", "--units"]),
        "sfdisk" => (
            &[
                "-d",
                "--dump",
                "-l",
                "--list",
                "-s",
                "--show-size",
                "-F",
                "--list-free",
                "-J",
                "--json",
                "--list-types",
            ],
            &["-q", "--quiet"],
        ),
        "sgdisk" => (
            &[
                "-p",
                "--print",
                "-v",
                "--verify",
                "-L",
                "--list-types",
                "-E",
                "--end-of-largest",
                "-F",
                "--first-in-largest",
            ],
            &[],
        ),
        "gdisk" => (&["-l"], &[]),
        "parted" => (
            &["-l", "--list"],
            &["-s", "--script", "-m", "--machine", "-j", "--json"],
        ),
        _ => return false,
    };
    let mut action = false;
    let mut command_words: Vec<&str> = Vec::new();
    for a in rest {
        if a.starts_with('-') {
            if actions.contains(a) {
                action = true;
            } else if !harmless.contains(a) {
                return false;
            }
        } else if cmd == "parted" && !a.starts_with('/') {
            command_words.push(a);
        }
    }
    if cmd == "parted" && !command_words.is_empty() {
        // `parted DEV print [free|all]` / `parted DEV p`: only print words are read-only.
        const PRINT_WORDS: &[&str] = &["print", "p", "free", "all", "list", "devices"];
        return command_words.iter().all(|w| PRINT_WORDS.contains(w))
            && command_words
                .iter()
                .any(|w| matches!(*w, "print" | "p" | "list" | "devices"));
    }
    action
}

/// Classes whose target is a device that may or may not hold the OS (user rulings 2026-12-10).
const TIERED: &[&str] = &[
    class::MKFS,
    class::FORMAT,
    class::WIPEFS,
    class::BLKDISCARD,
    class::SGDISK_ZAP,
    class::DISK_LABEL,
    class::CRYPTSETUP_ERASE,
    class::BADBLOCKS_WRITE,
];

fn has_variable(word: &str) -> bool {
    word.contains('$') || word.contains('`')
}

/// The device path words of a device-destroying verb: non-option words that spell a path
/// (absolute, or `./` / `../` relative). Labels, sizes, `mklabel gpt` are not paths.
fn path_operands(rest: &[&str]) -> Vec<String> {
    rest.iter()
        .filter(|a| !a.starts_with('-'))
        .filter_map(|a| super::words::first_shell_word(a).or_else(|| Some((*a).to_string())))
        .filter(|a| a.starts_with('/') || a.starts_with("./") || a.starts_with("../"))
        .collect()
}

/// `Some(detail)` when destroying these targets is an ABSOLUTE Deny: a target holds the OS, or
/// cannot be determined (does not exist, is a variable, is not a plain block device, the host
/// tables cannot be read). `None` when every target is determined to be a non-OS device, or an
/// ordinary file (a disk image). Never `None` for "could not look": that is `Some`.
fn absolute_detail(targets: &[String], undetermined_word: bool) -> Option<String> {
    use super::host_devices::{classify, snapshot, Tier};
    use harness_core::verdict::Determination;
    use std::os::unix::fs::FileTypeExt;
    if undetermined_word {
        return Some("the target is a variable or substitution the line does not determine".into());
    }
    if targets.is_empty() {
        return Some("no device target could be read from the command".into());
    }
    let mut host = None;
    for t in targets {
        let meta = match std::fs::metadata(t) {
            Ok(m) => m,
            Err(e) => {
                return Some(format!(
                    "{t} cannot be examined ({e}), so what it is is unknown"
                ))
            }
        };
        let ft = meta.file_type();
        if ft.is_char_device() {
            return Some(format!(
                "{t} is a character device, not a block device that can be placed"
            ));
        }
        if !ft.is_block_device() {
            continue; // a plain file / directory: a disk image, not a device
        }
        let Some(name) = std::fs::canonicalize(t)
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        else {
            return Some(format!("{t} cannot be resolved to a device name"));
        };
        if host.is_none() {
            host = Some(match snapshot() {
                Determination::Known(f) => f,
                Determination::Undetermined(_) => {
                    return Some(
                        "the host's mount / swap / block tables cannot be read, so which device holds the OS is unknown"
                            .into(),
                    )
                }
            });
        }
        if let Some(facts) = &host {
            match classify(&name, facts) {
                Tier::Os(why) | Tier::Undetermined(why) => return Some(why),
                Tier::NonOs => {}
            }
        }
    }
    None
}

/// An observed shape of class `cls` on `rest`, judged with the device tier (user rulings
/// 2026-12-10): a device-destroying class whose target holds the OS or cannot be determined is
/// ABSOLUTE ([`class::DEVICE_ABSOLUTE`], marked in the rules); a determined non-OS target keeps
/// the class's own careful Deny. The physical / firmware classes are marked in the rules
/// whatever the target.
fn judge_shape(cls: &'static str, rest: &[&str], _ctx: &Ctx<'_>) -> Decision {
    if TIERED.contains(&cls) {
        let undetermined = rest.iter().any(|a| !a.starts_with('-') && has_variable(a));
        if let Some(detail) = absolute_detail(&path_operands(rest), undetermined) {
            return judge(&facts_of(
                class::DEVICE_ABSOLUTE,
                format!("this destroys a device and {detail}"),
            ));
        }
    }
    judge(&facts_of(cls, String::new()))
}

/// `dd of=<device>`: `None` when the `of=` is an ordinary file (the fileops rules judge it).
/// An `of=` that cannot be determined is a device that cannot be determined: absolute.
pub(super) fn dd_device(rest: &[&str], ctx: &Ctx<'_>) -> Option<Decision> {
    let of = super::rm::dd_of_operands(rest, ctx.scope.home_real());
    let devices: Vec<String> = of
        .targets
        .iter()
        .filter(|t| super::fileops::decide::dd_target_is_device(t))
        .cloned()
        .collect();
    if !of.undetermined && devices.is_empty() {
        return None;
    }
    // A determined device AND a word the line leaves open: the device is the harm, not the
    // variable, so the reason must not read as "only a variable" (the per-command re-judge hands
    // that case to the whole line, which binds it).
    let detail = if of.undetermined && !devices.is_empty() {
        Some("a further word of the command is a variable or substitution the line does not determine".to_string())
    } else {
        absolute_detail(&devices, of.undetermined)
    };
    Some(match detail {
        Some(detail) => judge(&facts_of(
            class::DEVICE_ABSOLUTE,
            format!("dd of= writes raw bytes over a device and {detail}"),
        )),
        None => judge(&facts_of(class::DD_DEVICE, String::new())),
    })
}

/// True when `cmd rest` is a `dd` / `shred` whose target is a data-holding device (or an
/// undetermined `dd of=`): the device tier above already judged it, so the generic
/// system-directory marking (`harm_mark`, which would mark every `/dev/...` target) must not
/// re-mark a careful verdict.
pub(super) fn names_device(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> bool {
    match cmd {
        "dd" => {
            let of = super::rm::dd_of_operands(rest, ctx.scope.home_real());
            of.undetermined
                || of
                    .targets
                    .iter()
                    .any(|t| super::fileops::decide::dd_target_is_device(t))
        }
        "shred" => shred_device_targets(rest).is_some(),
        _ => false,
    }
}

/// The literal device operands of a `shred`, `None` when it names none.
fn shred_device_targets(rest: &[&str]) -> Option<Vec<String>> {
    let ops = positional_operands(
        rest,
        &["-n", "--iterations", "-s", "--size", "--random-source"],
    );
    let devices: Vec<String> = ops
        .iter()
        .filter(|o| !has_variable(o))
        .map(|o| super::words::first_shell_word(o).unwrap_or_else(|| o.to_string()))
        .filter(|o| super::fileops::decide::dd_target_is_device(o))
        .collect();
    (!devices.is_empty()).then_some(devices)
}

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
    // A device target is judged by the device tier (user rulings 2026-12-10): the OS disk and an
    // undeterminable device are absolute, a determined non-OS device keeps the careful Deny.
    if let Some(devices) = shred_device_targets(rest) {
        return match absolute_detail(&devices, false) {
            Some(detail) => judge(&facts_of(
                class::DEVICE_ABSOLUTE,
                format!("shred destroys a device and {detail}"),
            )),
            None => judge(&facts_of(class::SHRED, String::new())),
        };
    }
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
pub(super) fn verb_deny(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Option<Decision> {
    if cmd.starts_with("mkfs") {
        return Some(judge_shape(class::MKFS, rest, ctx));
    }
    // macOS / BSD `newfs`, `newfs_hfs`, `newfs_msdos`, ... (user ruling 2026-12-08).
    if cmd == "newfs" || cmd.starts_with("newfs_") {
        return Some(judge_shape(class::FORMAT, rest, ctx));
    }
    SHAPES
        .iter()
        .find(|s| s.names.contains(&cmd) && s.args.matches(cmd, rest))
        .map(|s| judge_shape(s.class, rest, ctx))
}
