//! System-harm marking of the SHAPE Denies (backlog 3c750df2, user rulings
//! 2026-11-07: 「いかなる理由であれシステムに害になるコマンドはdenyすべし」 /
//! 「1は絶対にdenyでいい」).
//!
//! The shape rules (`find -delete`, `truncate`, `shred`, recursive
//! `chmod`/`chown`, `dd of=`, recursive/wildcard `rm`, `osascript` telling an
//! app to delete) answer a plain [`Decision::deny`] that measures the SHAPE,
//! not the target, so a repeat of `find /etc -delete` or `rm -rf ~` was
//! downgraded to an Ask by the binary's repeat rule (`downgrade_on_repeat`).
//! [`mark_system_harm`] places the targets of such a Deny (are they the SYSTEM
//! or the home directory itself, [`harms_system`]) and reports that as the
//! facts of a [`HarmFacts`] record; since mig-c11-system-harm-mark
//! (2026-12-03) the decision to mark is made by `rules/system_harm_mark.toml`
//! (a marked Deny with the reason unchanged), so the repeat stays a Deny.
//!
//! It only ever turns a plain Deny into a marked Deny: an `Allow` or `Ask`
//! passes through untouched, so it can neither admit nor block anything the
//! rule did not already refuse. A target it cannot place (an expansion, a
//! quoted word, a relative path with no known base) is reported as
//! `system_target = false`, the rule answers the unmarked Deny and that Deny
//! keeps the repeat downgrade it had before, i.e. the pre-existing answer.
//! A record no rule covers, an Undetermined engine outcome, or a rule that
//! answers anything but a Deny, is refused as a MARKED Deny (the restrictive
//! side: the marked Deny is never downgraded on repeat).

use super::fileops::{chmod_mode_and_targets, chown_owner_and_targets, positional_operands};
use super::words::{has_short, normalized_command};
use super::Ctx;
use crate::facts::harm::HarmFacts;
use crate::model::{Decision, SYSTEM_HARM_MARK};
use harness_core::verdict::Determination;

/// [`super::analyze_command_at`], its verdict passed through
/// [`mark_system_harm`]. The command-word loops of `detect.rs` call this.
pub(super) fn analyze_command_at(
    tokens: &[&str],
    idx: usize,
    depth: usize,
    seg: Option<&str>,
    ctx: &Ctx<'_>,
) -> Decision {
    let verdict = super::analyze_command_at(tokens, idx, depth, seg, ctx);
    mark_system_harm(tokens, idx, ctx, verdict)
}

/// The verdict of the command at `tokens[idx]`, re-issued as a system-harm
/// Deny when it is a plain Deny whose command targets the system or the home
/// directory. See the module doc.
fn mark_system_harm(tokens: &[&str], idx: usize, ctx: &Ctx<'_>, decision: Decision) -> Decision {
    let Decision::Deny(reason) = &decision else {
        return decision;
    };
    if decision.is_system_harm() {
        return decision;
    }
    let cmd = normalized_command(tokens[idx]);
    let rest = &tokens[idx + 1..];
    // `dd` / `shred` on a device were judged by the device tier (user rulings 2026-12-10): the
    // OS disk or an undeterminable device is already marked, and a determined non-OS device is a
    // CAREFUL Deny that this generic `/dev` marking must not turn absolute.
    if super::device_call::names_device(&cmd, rest, ctx) {
        return decision;
    }
    let targets: Vec<String> = match cmd.as_str() {
        "rm" => rm_operands(rest),
        "find" if rest.contains(&"-delete") || find_exec_remover(rest) => find_roots(rest),
        // `parallel rm -rf ::: /var`: the words after `:::` are what it removes.
        "parallel" if rest.iter().any(|t| normalized_command(t) == "rm") => rest
            .iter()
            .skip_while(|t| **t != ":::")
            .skip(1)
            .map(|t| (*t).to_string())
            .collect(),
        "truncate" => owned(positional_operands(
            rest,
            &["-s", "--size", "-r", "--reference", "-o", "--io-blocks"],
        )),
        "shred" => owned(positional_operands(
            rest,
            &["-n", "--iterations", "-s", "--size", "--random-source"],
        )),
        "chmod" if has_short(rest, 'R') || rest.contains(&"--recursive") => {
            owned(chmod_mode_and_targets(rest).1)
        }
        "chown" | "chgrp" if has_short(rest, 'R') || rest.contains(&"--recursive") => {
            owned(chown_owner_and_targets(rest).1)
        }
        // Quote-removed `of=` values (fail-open p0, 2026-11-20); an
        // undetermined word adds no target (not marked, the Deny stands).
        "dd" => super::rm::dd_of_operands(rest, ctx.scope.home_real()).targets,
        "osascript" if reason.contains("`osascript` tells ") => quoted_paths(&rest.join(" ")),
        _ => return decision,
    };
    // Shapes that reach a whole tree: recursive `rm`, `find -delete` / `-exec rm`,
    // `parallel rm`, recursive chmod/chown. (A glob widens an operand itself.)
    let wide = match cmd.as_str() {
        "rm" => has_short(rest, 'r') || has_short(rest, 'R') || rest.contains(&"--recursive"),
        "find" | "parallel" | "chmod" | "chown" | "chgrp" => true,
        _ => false,
    };
    let facts = HarmFacts {
        system_target: targets.iter().any(|t| harms_system_in(ctx, &cmd, t, wide)),
        reason: reason.clone(),
    };
    judge(&facts, decision)
}

/// Let `rules/system_harm_mark.toml` decide whether the plain Deny `decision`
/// is marked, and record a marked outcome for shadow composition. Only a Deny
/// is ever returned: an unmarked rule answer returns `decision` itself (already
/// recorded by the call site that produced it), everything the rules cannot
/// settle is refused as a marked Deny (never an unmarked pass-through).
fn judge(facts: &HarmFacts, decision: Decision) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::SystemHarmMark);
    let (outcome, rule_id) = rules.evaluate_harm(facts);
    let marked = match outcome {
        crate::ruleengine::Outcome::Covered(d @ Decision::Deny(_)) => {
            if !d.is_system_harm() {
                return decision;
            }
            d
        }
        crate::ruleengine::Outcome::Covered(_)
        | crate::ruleengine::Outcome::NotCovered
        | crate::ruleengine::Outcome::Undetermined(_) => {
            Decision::Deny(format!("{} {SYSTEM_HARM_MARK}", facts.reason))
        }
    };
    super::tee::record_callsite_outcome(&marked, rule_id.as_deref());
    marked
}

fn owned(v: Vec<&str>) -> Vec<String> {
    v.into_iter().map(str::to_string).collect()
}

/// Every non-flag word of an `rm`, and every word after `--`.
fn rm_operands(rest: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut after_dashdash = false;
    for t in rest {
        if !after_dashdash && *t == "--" {
            after_dashdash = true;
            continue;
        }
        if after_dashdash || !t.starts_with('-') {
            out.push((*t).to_string());
        }
    }
    out
}

/// True when a `find ... -delete` names the system or the home directory itself
/// among its search roots (the fact `find.system_harm`; same reading as the
/// marking above, so the engine's Deny carries the same mark).
pub(super) fn find_delete_harms_system(rest: &[&str], ctx: &Ctx<'_>) -> bool {
    find_roots(rest)
        .iter()
        .any(|t| harms_system_in(ctx, "find", t, true))
}

/// True when a `find` runs `rm` / `unlink` through `-exec`, `-execdir` or
/// `-ok` (the removal reaches every match under the roots).
fn find_exec_remover(rest: &[&str]) -> bool {
    rest.windows(2).any(|w| {
        matches!(w[0], "-exec" | "-execdir" | "-ok" | "-okdir")
            && matches!(normalized_command(w[1]).as_str(), "rm" | "unlink")
    })
}

/// find predicates whose next word is a FILE find writes (name table).
const FIND_OUTPUT_FILE_PREDICATES: &[&str] = &["-fprint", "-fprint0", "-fprintf", "-fls"];

/// True when a `find` output-file predicate ([`FIND_OUTPUT_FILE_PREDICATES`])
/// names a system / home path as the file it writes (the fact
/// `find.write_system`; same classifier as `find.system_harm`).
pub(super) fn find_output_harms_system(rest: &[&str], ctx: &Ctx<'_>) -> bool {
    rest.windows(2)
        .any(|w| FIND_OUTPUT_FILE_PREDICATES.contains(&w[0]) && harms_system(ctx, "find", w[1]))
}

/// `find`'s search roots: the words after its leading global options, up to
/// the first expression word.
fn find_roots(rest: &[&str]) -> Vec<String> {
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "-H" | "-L" | "-P" => i += 1,
            "-D" => i += 2,
            t if t.starts_with("-O") => i += 1,
            _ => break,
        }
    }
    rest[i.min(rest.len())..]
        .iter()
        .take_while(|t| !t.starts_with('-') && !matches!(**t, "(" | ")" | "!" | ","))
        .map(|t| (*t).to_string())
        .collect()
}

/// The double-quoted string literals of an AppleScript / JXA program that
/// spell an absolute or home path (`POSIX file "/etc/hosts"`).
fn quoted_paths(program: &str) -> Vec<String> {
    program
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|s| s.starts_with('/') || s.starts_with('~'))
        .map(str::to_string)
        .collect()
}

/// Account containers: deleting one deletes every home below it.
const HOME_CONTAINERS: &[&str] = &["/home", "/Users"];

/// True when `operand` of `verb` names `/`, a path at or below a system
/// directory ([`crate::scope::is_inside_system_dir`]), a raw disk device, the
/// home directory itself, or an irreplaceable home-level asset (`~/.ssh`,
/// `~/.gnupg`, a home dotfile — [`crate::scope::SafeRoots::irreplaceable_home_asset`]),
/// judged on the lexical absolute spelling and again with symlinks resolved.
/// A system path strictly inside a safe root the session owns is not system
/// harm; the home checks have no such escape. An operand that cannot be placed
/// answers `false` (not marked; the Deny itself stands).
///
/// Also the judge of the files an `rsync --del*` / `--remove-source-files`
/// deletes ([`super::system_paths`]): an rsync that empties `$HOME` or
/// `~/.ssh` is the same system harm as `rm -rf ~` (SUBSET.md ruling 3).
pub(super) fn harms_system(ctx: &Ctx<'_>, verb: &str, operand: &str) -> bool {
    harms_system_in(ctx, verb, operand, false)
}

/// [`harms_system`] with `wide`: the command's SHAPE reaches a whole tree
/// (recursive, `find -delete`, a glob), so `/var`, `/private/var` and `/srv`
/// count as system too. A single-file operation there keeps its base verdict.
/// Only the session's own TMPDIR (a safe root) escapes under `/var/folders`.
pub(super) fn harms_system_in(ctx: &Ctx<'_>, verb: &str, operand: &str, wide: bool) -> bool {
    // Statically readable spelling: quotes removed, a glob cut back to its
    // glob-free directory (emptying or thinning a directory harms it).
    let (spelled, globbed) = static_spelling(operand);
    // A quoted `~` is not tilde-expanded (it names the relative path `./~`).
    let tilde_ok = !operand.starts_with(['\'', '"']);
    let operand = spelled.as_str();
    let home = ctx.scope.home_real().map(|h| h.trim_end_matches('/'));
    let expanded = match home {
        Some(h) => ["${HOME}", "$HOME", "~"]
            .iter()
            .filter(|p| tilde_ok || **p != "~")
            .find_map(|p| {
                operand.strip_prefix(p).and_then(|rest| {
                    (rest.is_empty() || rest.starts_with('/')).then(|| format!("{h}{rest}"))
                })
            })
            .unwrap_or_else(|| operand.to_string()),
        None => operand.to_string(),
    };
    let Determination::Known(lexical) = ctx.scope.lexical_absolute(&expanded, ctx.base_for(verb))
    else {
        return false;
    };
    let mut candidates = vec![lexical.clone()];
    if let Some(real) = ctx.scope.resolve(&lexical) {
        candidates.push(real);
    }
    // System principle: a DANGLING symlink (`lnk -> /etc/x`, `x` absent) does not
    // `resolve`, yet a write through it creates/empties the target, so the
    // physical landing (symlinks followed even when the end is missing) counts too.
    // The landing is judged on ITS OWN, before any confinement of the spelling:
    // the link lies in the project, the file it writes does not.
    if let Some(Determination::Known(landing)) =
        super::protected_call::physical_landing(&lexical, None)
    {
        if landing != lexical
            && crate::scope::is_inside_system_dir(landing.trim_end_matches('/'))
            && ctx.confined_root(verb, &[landing.as_str()]).is_none()
        {
            return true;
        }
    }
    // The home directory and its irreplaceable assets have no escape: a
    // session whose project IS `$HOME` (cwd `~`) owns it as a safe root, and
    // `rm -rf ~` there is the worst case, not a confined one.
    // Also the user-account containers themselves (`/home`, `/Users`) and any
    // ancestor of the real home: deleting one deletes every home below it.
    // Only the session model's home counts (never the process environment).
    let is_home = |p: &str| {
        let p = p.trim_end_matches('/');
        HOME_CONTAINERS.contains(&p)
            // `/Users/<name>`, `/home/<name>`: some account's home directory.
            || p.rsplit_once('/')
                .is_some_and(|(parent, name)| !name.is_empty() && HOME_CONTAINERS.contains(&parent))
            || home.is_some_and(|h| p == h || (!p.is_empty() && h.starts_with(&format!("{p}/"))))
    };
    if candidates.iter().any(|p| is_home(p))
        || ctx
            .scope
            .irreplaceable_home_asset(&expanded, ctx.base_for(verb))
            .is_some()
    {
        return true;
    }
    // The session's own TMPDIR and everything inside it is never system harm,
    // the root itself included. Judged AFTER home: the home directory and its
    // assets keep their mark whatever TMPDIR says.
    if ctx.scope.within_own_temp(&lexical) {
        return false;
    }
    let is_system = |p: &str| {
        let p = p.trim_end_matches('/');
        p.is_empty()
            || crate::scope::is_inside_system_dir(p)
            || is_raw_disk(p)
            // `/var`, `/private/var`, `/srv` (and below, wildcard spellings
            // included): the deletion principle's table, minus `/dev`.
            || ((wide || globbed) && is_var_srv_system(p))
    };
    // A system path the session owns (a project checked out under `/opt` —
    // strictly inside a safe root, as for `rm_system_harm_deny`) escapes.
    // A glob names the CHILDREN of `lexical`: confinement is judged on one.
    let confine = if globbed {
        format!("{}/x", lexical.trim_end_matches('/'))
    } else {
        lexical.clone()
    };
    candidates.iter().any(|p| is_system(p))
        && ctx.confined_root(verb, &[confine.as_str()]).is_none()
}

/// True at or below `/var`, `/private/var` or `/srv` (the deletion principle's
/// table, minus `/dev`). `/var/folders` is included: only the session's own
/// TMPDIR escapes, through the safe-root confinement of the callers.
pub(super) fn is_var_srv_system(p: &str) -> bool {
    !p.starts_with("/dev") && crate::deletion::is_system_path(p)
}

/// The statically readable spelling of `operand`: quote characters removed
/// (when nothing expands or escapes inside), and, when it holds a glob, its
/// leading glob-free directory (`/var/log/*.log` -> `/var/log`; `/var/lo*` ->
/// `/var`; `./*` -> `.`). The flag says a glob was cut off.
fn static_spelling(operand: &str) -> (String, bool) {
    let plain = if operand.contains(['\\', '$', '`']) {
        operand.to_string()
    } else {
        operand.replace(['\'', '"'], "")
    };
    if !plain.contains(['*', '?', '[']) {
        return (plain, false);
    }
    let absolute = plain.starts_with('/');
    // Walk the components with each glob component standing for ONE unknown
    // directory (`\u{1}`): a later `..` pops it (or a real component below
    // it), so `T/*/../..` is the parent of `T`, not `T`. The dir is what lies
    // before the first unknown component left on the stack.
    let mut stack: Vec<&str> = Vec::new();
    for c in plain.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                if stack.last().is_some_and(|l| *l != "..") {
                    stack.pop();
                } else if !absolute {
                    stack.push("..");
                }
            }
            c if c.contains(['*', '?', '[']) => stack.push(UNKNOWN_COMPONENT),
            c => stack.push(c),
        }
    }
    let known: Vec<&str> = stack
        .into_iter()
        .take_while(|c| *c != UNKNOWN_COMPONENT)
        .collect();
    let dir = known.join("/");
    let dir = match (dir.is_empty(), absolute) {
        (true, true) => "/".to_string(),
        (true, false) => ".".to_string(),
        (false, true) => format!("/{dir}"),
        (false, false) => dir,
    };
    (dir, true)
}

/// Stands for one glob-matched directory component in [`static_spelling`].
const UNKNOWN_COMPONENT: &str = "\u{1}";

/// A block device that IS a disk or partition (`/dev/disk0`, `/dev/rdisk2s1`,
/// `/dev/sda`, `/dev/nvme0n1`): raw bytes written there destroy a filesystem.
pub(super) fn is_raw_disk(p: &str) -> bool {
    let Some(name) = p.strip_prefix("/dev/") else {
        return false;
    };
    [
        "disk", "rdisk", "sd", "hd", "vd", "xvd", "nvme", "mmcblk", "mapper/", "dm-", "md",
    ]
    .iter()
    .any(|d| name.starts_with(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_disk_names() {
        assert!(is_raw_disk("/dev/disk0"));
        assert!(is_raw_disk("/dev/rdisk2s1"));
        assert!(!is_raw_disk("/dev/null"));
        assert!(!is_raw_disk("/dev/stdout"));
        assert!(!is_raw_disk("/tmp/disk0"));
    }

    #[test]
    fn operand_extraction() {
        assert_eq!(rm_operands(&["-rf", "~", "--", "-x"]), vec!["~", "-x"]);
        assert_eq!(find_roots(&["-L", "/etc", "-name", "x"]), vec!["/etc"]);
        assert_eq!(
            quoted_paths(r#"tell application "Finder" to delete POSIX file "/etc/hosts""#),
            vec!["/etc/hosts"]
        );
    }
}
