//! The fileops call site's decision step (fileops-migrate, 2026-12-01): facts in
//! (one [`Stage`] per call: the existing path classifiers applied in their
//! original order, reported as a word), the engine's verdict out
//! (`rules/fileops.toml`). Covers `cp` / `mv` / `install` / `ln`,
//! `unlink` / `rmdir` / `touch` / `mkdir`, `truncate`, `chmod`,
//! `chown` / `chgrp` and `dd`. Holds no judgment itself: the verdict, its
//! reason and the rule id come from the engine; this file only decides which
//! classifier fired and what it said.
//!
//! The call happens per segment, after wrapper and shell-string unwrapping,
//! with that segment's `Ctx`. The system-directory pre-pass
//! ([`super::super::system_paths::system_mutation_verdict`]) that
//! `analyze_command_at` used to run before the verb match is the first stage
//! here for these verbs, so the engine (not the dispatcher) decides it and the
//! shadow composition sees its rule id.

use super::super::{
    harm_mark::harms_system_in, rm::dd_of_operands, scratch_tree::cp_recursive_verdict,
    system_paths, tee,
};
use super::{
    chmod_mode_and_targets, chown_owner_and_targets, copy_move_verdict, home_asset_deny,
    is_recursive_copy, legacy_copy_args, mode_removes_exec, mode_removes_read, parse_copy_args,
    positional_operands, protected_top_deny, write_targets,
};
use crate::detect::{
    has_short, has_unresolvable_expansion, protected_disarm_deny, protected_glob_deny,
    protected_reown_ask, protected_tree_deny, shape_deny_or_confined_ask, Ctx,
};
use crate::facts::fileops::{class, FileopsFacts};
use crate::model::Decision;
use crate::ruleengine::{Family, Outcome, RuleSet};

/// The verbs this module decides (the `command_at.rs` arms that call it).
pub(in crate::detect) fn is_fileops_verb(cmd: &str) -> bool {
    matches!(
        cmd,
        "cp" | "mv"
            | "install"
            | "ln"
            | "unlink"
            | "rmdir"
            | "touch"
            | "mkdir"
            | "truncate"
            | "chmod"
            | "chown"
            | "chgrp"
            | "dd"
    )
}

/// What the classifiers said about one call: the word of the stage that
/// decided and that classifier's own reason text.
struct Stage {
    class: &'static str,
    detail: String,
}

impl Stage {
    fn clean() -> Stage {
        Stage {
            class: class::CLEAN,
            detail: String::new(),
        }
    }

    fn word(class: &'static str, detail: impl Into<String>) -> Stage {
        Stage {
            class,
            detail: detail.into(),
        }
    }

    /// A path classifier's output as a stage word: the classifier (`deny` /
    /// `ask` word pair) and the weight it returned. `Allow` is "no objection".
    fn tagged(deny: &'static str, ask: &'static str, d: Decision) -> Stage {
        match d {
            Decision::Allow => Stage::clean(),
            Decision::Deny(r) => Stage::word(deny, r),
            Decision::Ask(r) => Stage::word(ask, r),
        }
    }

    /// The output of [`shape_deny_or_confined_ask`] (optionally widened by
    /// `or_root_itself`): `Allow` means every target resolved inside a safe root
    /// (ruling 2026-12-08: no objection), an Ask (only from `or_root_itself`) means
    /// a safe root itself, a Deny means it could not be placed.
    fn shape(d: Decision) -> Stage {
        match d {
            Decision::Ask(r) => Stage::word(class::SHAPE_CONFINED, r),
            Decision::Deny(r) => Stage::word(class::SHAPE_UNCONFINED, r),
            Decision::Allow => Stage::clean(),
        }
    }

    fn is_clean(&self) -> bool {
        self.class == class::CLEAN
    }
}

/// Whether the call is recursive in the sense its verb's rules use (a fact, not a verdict).
fn recursive_flag(cmd: &str, rest: &[&str]) -> bool {
    match cmd {
        "cp" => is_recursive_copy(rest),
        "chmod" | "chown" | "chgrp" => has_short(rest, 'R') || rest.contains(&"--recursive"),
        _ => false,
    }
}

/// Evaluate one stage by the bundled fileops rules, and record the outcome for
/// the shadow composition (the collector tee shares). An outcome the rules do
/// not cover is an Ask, never an Allow.
fn decide(cmd: &str, rest: &[&str], stage: Stage) -> Decision {
    let facts = FileopsFacts {
        tool: cmd.to_string(),
        recursive: recursive_flag(cmd, rest),
        classes: vec![stage.class.to_string()],
        detail: stage.detail,
        ..FileopsFacts::default()
    };
    evaluate(&facts)
}

/// A never-deleted-top Deny (`protected_top_deny`) raised by a verb outside the
/// fileops arm (`find -delete`), routed through the same `fileops-home-asset`
/// rule as `mv`'s so the mission filter keeps its reason (backlog 5f613825).
pub(in crate::detect) fn home_asset_decision(tool: &str, deny: Decision) -> Decision {
    let stage = Stage::tagged(class::HOME_ASSET_DENY, class::HOME_ASSET_ASK, deny);
    decide(tool, &[], stage)
}

/// One git write target the code could not judge by a path classifier, as a
/// fact: the class word (`class::GIT_WRITE_*`) plus the names the rule's own
/// sentence mentions. The weight and the reason text are `rules/fileops.toml`'s.
pub(super) fn decide_git_write(
    class: &'static str,
    action: &str,
    path: &str,
    why: &str,
) -> Decision {
    evaluate(&FileopsFacts {
        tool: "git".to_string(),
        classes: vec![class.to_string()],
        action: action.to_string(),
        path: path.to_string(),
        why: why.to_string(),
        ..FileopsFacts::default()
    })
}

fn evaluate(facts: &FileopsFacts) -> Decision {
    let (outcome, rule_id) = RuleSet::bundled_for(Family::Fileops).evaluate_fileops(facts);
    let decision = match outcome {
        Outcome::Covered(d) => d,
        Outcome::NotCovered => Decision::ask(
            "fileops was not covered by any declarative rule; blastguard refuses to guess",
        ),
        Outcome::Undetermined(why) => Decision::ask(why),
    };
    tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

fn equals_deny(cmd: &str, w: &str) -> Decision {
    Decision::deny_system_harm(format!(
        "`{cmd} {w}`: zsh expands the unquoted `{w}` to the PATH program's path (a system \
         directory), so this {cmd} mutates a system file"
    ))
}

/// The `=word` rule of [`fileops_decision`] for `shred` and `tee` (backlog
/// cc26864c), whose every operand is a write target. Redirections and option
/// values (`shred --random-source =x` is a read) are not operands.
pub(in crate::detect) fn equals_write_target_deny(cmd: &str, rest: &[&str]) -> Option<Decision> {
    let value_flags: &[&str] = match cmd {
        "shred" => &["-n", "--iterations", "-s", "--size", "--random-source"],
        _ => &[],
    };
    // `rest` is split on blanks, so `'a =ls'` arrives as two pieces: rejoin by
    // quoting. An unterminated quote keeps the pieces (the strict side).
    let raw = crate::detect::printf_eval::split_raw_words(&rest.join(" "));
    let words: Vec<&str> = match &raw {
        Some(w) => w.iter().map(String::as_str).collect(),
        None => rest.to_vec(),
    };
    super::positional_operands(&words, value_flags)
        .into_iter()
        .find(|w| w.len() > 1 && w.starts_with('='))
        .map(|w| equals_deny(cmd, w))
}

/// The decision for one fileops call (one segment): the system pre-pass stage,
/// then the verb's own classifier stage, each evaluated by the rules. A Deny
/// from either stands; otherwise the system stage's Ask (it was recorded
/// first) outranks the verb's own Ask.
pub(in crate::detect) fn fileops_decision(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    // The segment's words are split on blanks with their quoting kept, so a
    // quoted operand with a space (`'/etc/new file'`, `/etc/new\ file`) arrives
    // in pieces and its last piece (`file'`) reads as a relative path. Rejoin
    // by the shell's quoting rules first (the system pre-pass does the same).
    // zsh equals expansion (ruling 2026-11-30, 「zshでは危険だがbashでは安全ならすべてDeny」):
    // an unquoted `=word` operand is the PATH program `word` (a system path),
    // not a file under the cwd. A chmod mode (`=rw`, `=x`) is the one other
    // reading of a leading `=`, so it is skipped for the permission verbs.
    let is_mode = |w: &str| {
        matches!(cmd, "chmod" | "chown" | "chgrp")
            && w[1..].chars().all(|c| "rwxXstugo,=+-".contains(c))
    };
    // For the copy verbs only the destination is mutated; a `=word` SOURCE is
    // a plain read of the program file.
    let dest_only = matches!(cmd, "cp" | "install" | "ln");
    let n = rest.len();
    if let Some((_, w)) = rest.iter().enumerate().find(|(i, w)| {
        w.len() > 1
            && w.starts_with('=')
            && !is_mode(w)
            && (!dest_only
                || *i + 1 == n
                || (*i > 0 && matches!(rest[*i - 1], "-t" | "--target-directory")))
    }) {
        return equals_deny(cmd, w);
    }
    let words = crate::detect::vars::quote_aware_words(&rest.join(" "));
    let rest: Vec<&str> = words.iter().map(String::as_str).collect();
    let rest = rest.as_slice();
    if let Some(d) = super::main_tree_untracked_deny(cmd, rest, ctx) {
        return d;
    }
    let system = Stage::tagged(
        class::SYSTEM_DENY,
        class::SYSTEM_ASK,
        system_paths::system_mutation_verdict(cmd, rest, ctx),
    );
    let system = if system.is_clean() {
        None
    } else {
        Some(decide(cmd, rest, system))
    };
    if let Some(d) = system.as_ref().filter(|d| d.is_deny()) {
        return d.clone();
    }
    let own = decide(cmd, rest, verb_stage(cmd, rest, ctx));
    if own.is_deny() {
        return own;
    }
    match system {
        Some(d) if d.is_blocking() => d,
        _ => own,
    }
}

fn verb_stage(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    match cmd {
        "cp" | "mv" | "install" | "ln" => copy_move_stage(cmd, rest, ctx),
        "unlink" | "rmdir" | "touch" | "mkdir" => unlink_stage(cmd, rest, ctx),
        "truncate" => truncate_stage(rest, ctx),
        "dd" => dd_stage(rest, ctx),
        "chmod" => chmod_stage(rest, ctx),
        "chown" | "chgrp" => chown_stage(cmd, rest, ctx),
        // Not a fileops verb: no word, so no rule matches and the engine asks.
        _ => Stage::word("unknown_verb", String::new()),
    }
}

/// `cp` / `mv` / `install` / `ln`: the destination (and, for `mv`, the source)
/// classification, on a split argv.
fn copy_move_stage(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    let args = match parse_copy_args(cmd, rest) {
        Ok(a) => a,
        // The split is unknown, so no classification below may be trusted to
        // have judged the real destination. A Deny the heuristic split still
        // finds stands; anything else is "operands undetermined".
        Err(why) => {
            let legacy = copy_move_verdict(cmd, rest, ctx, &legacy_copy_args(rest));
            if legacy.is_deny() {
                return Stage::tagged(class::DEST_DENY, class::DEST_ASK, legacy);
            }
            return Stage::word(
                class::ARGS_UNDETERMINED,
                format!(
                    "blastguard cannot determine the operands of this `{cmd}` ({why}), so it \
cannot tell which path it writes (or, for mv, removes) and refuses to guess"
                ),
            );
        }
    };
    // Backlog 5f613825: a move takes its sources away like `rm` does, so a source
    // that is a never-deleted top (`~/.claude`, `~/.claude/projects`,
    // `/mnt/<d>/Users[/<name>]`) is refused with the same `protected_top`
    // judgement. Its own class: the reason is kept by the mission filter.
    if cmd == "mv" {
        let sources: &[&str] = if args.target_dir.is_some() {
            &args.operands
        } else {
            args.operands.split_last().map_or(&[], |(_, init)| init)
        };
        // A `find -exec` placeholder is not a path: `copy_move_verdict` Asks on it.
        if let Some(d) = sources
            .iter()
            .filter(|s| !s.contains("{}"))
            .find_map(|s| protected_top_deny(ctx, "mv source", s))
        {
            return Stage::tagged(class::HOME_ASSET_DENY, class::HOME_ASSET_ASK, d);
        }
    }
    let verdict = copy_move_verdict(cmd, rest, ctx, &args);
    // Backlog ef7c9fbe: a recursive `cp` creates a whole tree; outside the
    // managed places an otherwise-clean one is questioned (the landing check
    // answers only for a copy no destination classifier objected to).
    if cmd == "cp" && is_recursive_copy(rest) && matches!(verdict, Decision::Allow) {
        let landing = cp_recursive_verdict(ctx, Decision::Allow, args.target_dir, &args.operands);
        return Stage::tagged(class::LANDING_DENY, class::LANDING_ASK, landing);
    }
    Stage::tagged(class::DEST_DENY, class::DEST_ASK, verdict)
}

/// Backlog 21b3faad: the decision for a `cp` / `mv` / `install` whose
/// DESTINATION is spelled through an expansion (`L=/etc/hosts; cp x $L`).
/// `resolve` is the line's own resolution, then the AST evaluator's (see
/// `rm::known_path_harm`). Every resolved destination is substituted back into
/// the argv and decided like the literal spelling, so the two cannot disagree;
/// the first Deny wins, else the first Ask. A destination that cannot be resolved is an Ask,
/// never an Allow (CLAUDE.md section 3). A destination with no expansion is not
/// this function's: it returns `Allow` and leaves the literal decision to
/// [`fileops_decision`].
pub(in crate::detect) fn copy_move_expanded_decision(
    cmd: &str,
    rest: &[&str],
    ctx: &Ctx<'_>,
    resolve: &dyn Fn(&str) -> Option<Vec<String>>,
) -> Decision {
    if !matches!(cmd, "cp" | "mv" | "install") {
        return Decision::Allow;
    }
    // A split failure is the literal decision's Ask / Deny.
    let Ok(args) = parse_copy_args(cmd, rest) else {
        return Decision::Allow;
    };
    let dest = match args.target_dir.clone() {
        Some(d) => d,
        None if args.operands.len() >= 2 => match args.operands.last() {
            Some(l) => (*l).to_string(),
            None => return Decision::Allow,
        },
        None => return Decision::Allow,
    };
    if !has_unresolvable_expansion(&dest) {
        return Decision::Allow;
    }
    let paths = match resolve(&dest) {
        Some(p) if !p.is_empty() => p,
        _ => {
            return decide(
                cmd,
                rest,
                Stage::word(
                    class::EXPANSION_UNRESOLVED,
                    format!(
                        "the destination `{dest}` of this `{cmd}` is spelled through an expansion \
blastguard cannot resolve, so it cannot tell which path is written and refuses to guess"
                    ),
                ),
            )
        }
    };
    let mut worst = Decision::Allow;
    for path in paths {
        let swapped: Vec<String> = rest.iter().map(|t| t.replace(&dest, &path)).collect();
        let swapped: Vec<&str> = swapped.iter().map(String::as_str).collect();
        let verdict = decide(cmd, &swapped, copy_move_stage(cmd, &swapped, ctx));
        if verdict.is_deny() {
            return verdict;
        }
        if matches!(worst, Decision::Allow) {
            worst = verdict;
        }
    }
    worst
}

/// `unlink` / `rmdir` (the single-file and empty-directory twins of `rm`) and the
/// creation verbs `touch` / `mkdir`: the protected / home-asset / create classifiers
/// over each operand, in their original order.
fn unlink_stage(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    if matches!(cmd, "touch" | "mkdir") {
        return Stage::tagged(
            class::CREATE_DENY,
            class::CREATE_ASK,
            write_targets::analyze_create(cmd, rest, ctx),
        );
    }
    for op in positional_operands(rest, &[]) {
        if let Some(d) = protected_disarm_deny(ctx, cmd, op) {
            return Stage::tagged(class::PROTECTED_DISARM_DENY, class::PROTECTED_DISARM_ASK, d);
        }
        if let Some(d) = protected_tree_deny(ctx, cmd, op) {
            return Stage::tagged(class::PROTECTED_TREE_DENY, class::PROTECTED_TREE_ASK, d);
        }
        if let Some(d) = protected_glob_deny(&format!("{cmd} operand"), op) {
            return Stage::tagged(class::PROTECTED_GLOB_DENY, class::PROTECTED_GLOB_ASK, d);
        }
        if let Some(d) = home_asset_deny(ctx, cmd, op).or_else(|| protected_top_deny(ctx, cmd, op))
        {
            return Stage::tagged(class::HOME_ASSET_DENY, class::HOME_ASSET_ASK, d);
        }
    }
    Stage::clean()
}

/// `truncate`: S6-4 Known Allow (every target a literal in Scratch / OwnWorktree,
/// none naming command-running config), else the shape of the command placed by
/// the location model (Round: `truncate -s 0 target/log.txt` and
/// `truncate -s 0 /usr/lib/libc.so` were once the same verdict).
fn truncate_stage(rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    if tee::known_allow("truncate", rest, ctx) {
        return Stage::word(class::KNOWN_ALLOW, String::new());
    }
    // Mission filter (ruling 2026-12-08): the generic shape Deny below is dropped
    // for ordinary files, so a truncate that empties a protected / home-asset
    // target must be classified here, the way `unlink_stage` classifies `rm`.
    for op in positional_operands(
        rest,
        &["-s", "--size", "-r", "--reference", "-o", "--io-blocks"],
    ) {
        if let Some(d) = protected_disarm_deny(ctx, "truncate", op) {
            return Stage::tagged(class::PROTECTED_DISARM_DENY, class::PROTECTED_DISARM_ASK, d);
        }
        if let Some(d) = protected_tree_deny(ctx, "truncate", op) {
            return Stage::tagged(class::PROTECTED_TREE_DENY, class::PROTECTED_TREE_ASK, d);
        }
        if let Some(d) = protected_glob_deny("truncate operand", op) {
            return Stage::tagged(class::PROTECTED_GLOB_DENY, class::PROTECTED_GLOB_ASK, d);
        }
        // A final-component glob that may expand onto a Q3/Q4 deny-target row
        // (`{W}/*gitconfig` under `shopt -s dotglob` reaches `**/.gitconfig`) is
        // refused like the `>` / `tee` form: truncating it empties that file.
        // Without this the generic shape Deny below was dropped by the mission
        // filter and the glob operand was Allow (backlog 4c9b5b32 item 6).
        if let Some(d) = crate::detect::ast::redirect_glob_deny_target(op, false, ctx.scope) {
            return Stage::tagged(class::PROTECTED_GLOB_DENY, class::PROTECTED_GLOB_ASK, d);
        }
        if let Some(d) = home_asset_deny(ctx, "truncate", op) {
            return Stage::tagged(class::HOME_ASSET_DENY, class::HOME_ASSET_ASK, d);
        }
        // `protected_disarm_deny` lifts protected paths inside the own worktree
        // checkout; `known_allow` above already returned for the lifted ones, so a
        // protected path that reaches here (e.g. `.claude/settings*.json`) stays refused.
        if crate::exclude::is_protected_path(op) {
            return Stage::tagged(
                class::PROTECTED_DISARM_DENY,
                class::PROTECTED_DISARM_ASK,
                Decision::deny(format!(
                    "truncate disarms a protected gate/config path ({op}) without writing to it \
— it controls which hooks, gates or policies run, so blastguard refuses"
                )),
            );
        }
    }
    Stage::shape(shape_deny_or_confined_ask(
        ctx,
        "truncate",
        "truncate",
        &positional_operands(
            rest,
            &["-s", "--size", "-r", "--reference", "-o", "--io-blocks"],
        ),
        "truncate can shrink a file to zero bytes",
    ))
}

/// `dd`: S6-5 Known Allow, else whether it writes through `of=` (read from the
/// shell-unquoted words; a word that may expand to `of=` counts).
fn dd_stage(rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    if tee::known_allow("dd", rest, ctx) {
        Stage::word(class::KNOWN_ALLOW, String::new())
    } else {
        let of = dd_of_operands(rest, ctx.scope.home_real());
        // Disk destruction is a write to a DEVICE (policy 2b). An `of=` whose value
        // the text does not determine stays refused (target-variable rule).
        if of.undetermined || of.targets.iter().any(|t| dd_target_is_device(t)) {
            return Stage::word(
                class::DD_OF_WRITE,
                "dd with of= writes raw bytes over a device (or a target that cannot be determined)",
            );
        }
        // An ordinary file target is an ordinary write: only the protected /
        // home-asset classes (the way `truncate_stage` classifies its targets) apply.
        for op in &of.targets {
            if harms_system_in(ctx, "dd", op, false) {
                return Stage::word(
                    class::DD_OF_WRITE,
                    "dd with of= writes raw bytes over a system path",
                );
            }
            // Before the protected_* classes below: they have no `dd` rule, so a hit
            // there is dark (item 19: `.git/worktrees/x/config` stayed Allow).
            // backlog 4c9b5b32 item 14: `dd of={P}/hooks/hooks.json` from a linked
            // worktree overwrote the main checkout's hook wiring while `tee` refused.
            if tee::overwrite_names_command_running_config(op, ctx) {
                return Stage::word(
                    class::DD_COMMAND_CONFIG,
                    format!(
                        "dd overwrites command-running configuration ({op}) — it controls which \
hooks or commands run, so blastguard refuses"
                    ),
                );
            }
            if let Some(d) = protected_disarm_deny(ctx, "dd", op) {
                return Stage::tagged(class::PROTECTED_DISARM_DENY, class::PROTECTED_DISARM_ASK, d);
            }
            if let Some(d) = protected_tree_deny(ctx, "dd", op) {
                return Stage::tagged(class::PROTECTED_TREE_DENY, class::PROTECTED_TREE_ASK, d);
            }
            if let Some(d) = home_asset_deny(ctx, "dd", op) {
                return Stage::tagged(class::HOME_ASSET_DENY, class::HOME_ASSET_ASK, d);
            }
            if crate::exclude::is_protected_path(op) {
                return Stage::tagged(
                    class::PROTECTED_DISARM_DENY,
                    class::PROTECTED_DISARM_ASK,
                    Decision::deny(format!(
                        "dd overwrites a protected gate/config path ({op}) — it controls which \
hooks, gates or policies run, so blastguard refuses"
                    )),
                );
            }
        }
        Stage::clean()
    }
}

/// Pseudo devices `dd of=` may name harmlessly (they hold no disk data).
const PSEUDO_DEVICES: &[&str] = &[
    "null", "zero", "full", "random", "urandom", "stdout", "stderr", "stdin", "tty",
];

/// True when a `dd of=` value names a device that can hold data: a lexically
/// normalised `/dev/<name>` that is not a pseudo device, or an existing path that
/// resolves (symlinks followed) to a block / character device other than those.
pub(in crate::detect) fn dd_target_is_device(of: &str) -> bool {
    let mut parts: Vec<&str> = Vec::new();
    for seg in of.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let lexical_dev = of.starts_with('/') && parts.first() == Some(&"dev");
    if lexical_dev {
        let rest = &parts[1..];
        let pseudo = match rest {
            [name] => PSEUDO_DEVICES.contains(name),
            ["fd", n] => n.bytes().all(|b| b.is_ascii_digit()),
            _ => false,
        };
        return !pseudo;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        if let Ok(meta) = std::fs::metadata(of) {
            let ft = meta.file_type();
            if ft.is_block_device() || ft.is_char_device() {
                // Resolved device that is not under a pseudo name: refuse.
                return std::fs::canonicalize(of)
                    .map(|p| {
                        let p = p.to_string_lossy().into_owned();
                        !PSEUDO_DEVICES.iter().any(|n| p == format!("/dev/{n}"))
                    })
                    .unwrap_or(true);
            }
        }
    }
    false
}

/// `chmod`: recursive = the shape of the command (a safe root itself is
/// acceptable, unlike `rm`); otherwise a mode that removes read or exec (or one that
/// could not be located) is a disarm candidate, so each target gets the
/// protected classifiers.
fn chmod_stage(rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    if has_short(rest, 'R') || rest.contains(&"--recursive") {
        let targets = chmod_mode_and_targets(rest).1;
        return Stage::shape(
            shape_deny_or_confined_ask(
                ctx,
                "chmod",
                "recursive chmod (-R)",
                &targets,
                "recursive chmod re-permissions a whole tree",
            )
            .or_root_itself(ctx, "chmod", "recursive chmod (-R)", &targets),
        );
    }
    let (mode, targets) = chmod_mode_and_targets(rest);
    // A chmod whose mode could not be located is not a harmless chmod; treat it
    // as disarming (restrictive). A shell-script hook needs READ as well as exec.
    if !mode
        .map(|m| mode_removes_exec(m) || mode_removes_read(m))
        .unwrap_or(true)
    {
        return Stage::clean();
    }
    for t in targets {
        if let Some(d) = protected_disarm_deny(ctx, "chmod", t) {
            return Stage::tagged(class::PROTECTED_DISARM_DENY, class::PROTECTED_DISARM_ASK, d);
        }
        if let Some(d) = protected_tree_deny(ctx, "chmod", t) {
            return Stage::tagged(class::PROTECTED_TREE_DENY, class::PROTECTED_TREE_ASK, d);
        }
        if let Some(d) = protected_glob_deny("chmod target", t) {
            return Stage::tagged(class::PROTECTED_GLOB_DENY, class::PROTECTED_GLOB_ASK, d);
        }
    }
    Stage::clean()
}

/// `chown` / `chgrp`: recursive = the shape of the command (the first positional
/// operand is the OWNER spec, not a path); otherwise each target gets the
/// protected re-own classifier.
fn chown_stage(verb: &str, rest: &[&str], ctx: &Ctx<'_>) -> Stage {
    if has_short(rest, 'R') || rest.contains(&"--recursive") {
        let operands = positional_operands(rest, &[]);
        let targets = operands.get(1..).unwrap_or(&[]);
        return Stage::shape(
            shape_deny_or_confined_ask(
                ctx,
                "chown",
                "recursive chown (-R)",
                targets,
                "recursive chown re-owns a whole tree",
            )
            .or_root_itself(ctx, "chown", "recursive chown (-R)", targets),
        );
    }
    let (_owner, targets) = chown_owner_and_targets(rest);
    for t in targets {
        if let Some(d) = protected_reown_ask(ctx, verb, t) {
            return Stage::tagged(class::REOWN_DENY, class::REOWN_ASK, d);
        }
    }
    Stage::clean()
}
