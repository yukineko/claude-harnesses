//! The `tee` call site of `detect.rs`'s command-word match, and the redirect
//! helpers `detect.rs` shares with it (moved here from `detect.rs`,
//! file-growth cap).
//!
//! `tee`'s verdict is NOT decided here (tee-migrate, 2026-12-01): this module
//! extracts the facts of one `tee` segment ([`tee_facts`]: path classification
//! by the existing classifiers, reported as words) and the declarative rules
//! (`rules/tee.toml`, evaluated by [`crate::ruleengine`]) decide. The call
//! happens per segment, after wrapper and shell-string unwrapping, with that
//! segment's `Ctx`.

use super::ast::targets::tied_b1_targets;

#[path = "tee_physical.rs"]
mod physical;
use super::ast::{
    classify, names_command_running_config, names_command_running_config_if_placed,
    spelling_names_command_running_config, Effect, PathClass, PathCtx, Value,
};
use super::protected_call::system_landing_block;
use super::rm::has_unquoted_glob;
use super::words::{first_shell_word, is_bare_redirect_op, is_redirect_token};
use super::{positional_operands, protected_path_block, system_path_block, Ctx, Decision};
use crate::facts::tee::{class, TeeFacts};

/// Fact extraction (stage S6-3, user ruling 2026-11-20; moved here from the
/// removed `detect/known_allow.rs`): `true` ONLY when the AST evaluator ties
/// `cmd` + `rest` to evaluated top-level commands
/// ([`super::ast::targets::tied_b1_targets`]) and every target is a `Literal`
/// in Table C Scratch / OwnWorktree that does not name command-running
/// configuration. Anything else is `false` = "not Known". It states what was
/// observed; the rules (`rules/tee.toml`, `tee.known_allow`) conclude.
pub(super) fn known_allow(cmd: &str, rest: &[&str], ctx: &Ctx<'_>) -> bool {
    let tied = match cmd {
        "tee" => physical::tee_targets(rest),
        _ => tied_b1_targets(cmd, rest),
    };
    let Some(targets) = tied else {
        return false;
    };
    let pctx = PathCtx {
        scope: ctx.scope,
        hook_cwd: ctx.scope.session_cwd(),
        legacy: None,
    };
    !targets.is_empty()
        && targets.iter().all(|t| {
            matches!(t.target, Value::Literal(_))
                && matches!(
                    classify(t.effect, &t.target, &t.cwd, &pctx),
                    PathClass::Scratch | PathClass::OwnWorktree
                )
                && !names_command_running_config(&t.target, &t.cwd, &pctx)
                // The class above is LEXICAL; a write goes through a symlink, so
                // the physical landing must also be clear of system directories
                // (an unresolvable one is not "clear": CLAUDE.md section 3).
                && match &t.target {
                    Value::Literal(p) => system_landing_block(ctx, "tee target", p).is_none(),
                    _ => false,
                }
        })
}

/// The decision for one `tee` call (one segment): [`tee_facts`] evaluated by
/// the bundled tee rules. Holds no judgment itself; the verdict, its reason
/// and the rule id come from the engine. The outcome is also recorded for
/// [`collect_tee_outcome`] (shadow composition).
pub(super) fn tee_decision(rest: &[&str], ctx: &Ctx<'_>) -> Decision {
    let facts = tee_facts(rest, ctx);
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Tee);
    let (outcome, rule_id) = rules.evaluate_tee(&facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        // `evaluate_tee` on the tee rule set never yields these; an undecided
        // tee is refused, never allowed.
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "tee was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

type TeeOutcome = (Decision, Option<String>);

thread_local! {
    static TEE_OUTCOMES: std::cell::RefCell<Option<Vec<TeeOutcome>>> =
        const { std::cell::RefCell::new(None) };
}

/// Number of tee outcomes recorded so far (0 when nothing is collecting).
/// Pair with [`drop_unknown_head_tee_outcomes`].
pub(super) fn tee_outcome_mark() -> usize {
    TEE_OUTCOMES.with(|c| c.borrow().as_ref().map_or(0, Vec::len))
}

/// The tail behind an unknown head is re-judged only to learn whether the head
/// might run it; the caller already lowers a Deny there to Ask. The tee
/// outcomes recorded by that re-judgement (since `mark`) must not re-enter the
/// shadow composition as Deny, or the lowering is undone. System-harm outcomes
/// are kept: harm to the system stays Deny through any wrapper.
pub(super) fn drop_unknown_head_tee_outcomes(mark: usize) {
    TEE_OUTCOMES.with(|c| {
        if let Some(v) = c.borrow_mut().as_mut() {
            let mut i = 0;
            v.retain(|(d, _)| {
                let keep = i < mark || d.is_system_harm();
                i += 1;
                keep
            });
        }
    });
}

/// Number of call-site outcomes recorded so far in the current collector
/// (0 when nothing is collecting). Pair with [`callsite_outcomes_truncate`].
pub(super) fn callsite_outcomes_mark() -> usize {
    TEE_OUTCOMES.with(|c| c.borrow().as_ref().map_or(0, Vec::len))
}

/// Drop the outcomes recorded after `mark`. Used when a sub-analysis of text
/// that is NOT a shell line (a literal of a program that never hands a string
/// to a shell) earned only an Ask the caller discards: the discarded Ask must
/// not survive in the shadow collector either, or the composition re-raises it.
pub(super) fn callsite_outcomes_truncate(mark: usize) {
    TEE_OUTCOMES.with(|c| {
        if let Some(v) = c.borrow_mut().as_mut() {
            v.truncate(mark);
        }
    });
}

/// True when an Ask or Deny has already been recorded in the current collector
/// (false when nothing is collecting).
pub(super) fn callsite_blocking_outcome_recorded() -> bool {
    TEE_OUTCOMES.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|v| v.iter().any(|(d, _)| !matches!(d, Decision::Allow)))
    })
}

/// Record one call-site engine outcome for shadow composition. `tee`, `rm`,
/// `find` / `xargs` and fileops (`fileops/decide.rs`) are decided at their
/// call sites and share this collector: [`collect_tee_outcome`] returns the
/// most restrictive.
pub(super) fn record_callsite_outcome(decision: &Decision, rule_id: Option<&str>) {
    TEE_OUTCOMES.with(|c| {
        if let Some(v) = c.borrow_mut().as_mut() {
            v.push((decision.clone(), rule_id.map(str::to_string)));
        }
    });
}

/// Run `f` and return its result with the most restrictive engine outcome
/// ([`tee_decision`]) over every `tee` segment `f` analysed (`None` when no
/// `tee` segment was reached). Ties keep the last recorded (a wrapper such as `find -exec rm` records after its inner command, so the outer call site's rule id wins a tie). The previous collector
/// state is restored afterwards, so calls nest.
pub(crate) fn collect_tee_outcome<R>(f: impl FnOnce() -> R) -> (R, Option<TeeOutcome>) {
    struct Restore(Option<Vec<TeeOutcome>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let prev = self.0.take();
            TEE_OUTCOMES.with(|c| *c.borrow_mut() = prev);
        }
    }
    let prev = TEE_OUTCOMES.with(|c| c.borrow_mut().replace(Vec::new()));
    let guard = Restore(prev);
    let r = f();
    let got = TEE_OUTCOMES
        .with(|c| c.borrow().clone())
        .unwrap_or_default();
    drop(guard);
    let rank = |d: &Decision| match d {
        Decision::Allow => 0,
        Decision::Ask(_) => 1,
        Decision::Deny(_) => 2,
    };
    let mut best: Option<TeeOutcome> = None;
    for item in got {
        if best.as_ref().is_none_or(|b| rank(&item.0) >= rank(&b.0)) {
            best = Some(item);
        }
    }
    (r, best)
}

/// The facts of one `tee` call. Path classification reuses the existing
/// classifiers (protected / system path, Table C class, command-running
/// config, the absent-target probe, glob placement) and reports their result
/// as words ([`class`]); it concludes nothing.
///
/// `known_allow` is the new layer's Known Allow
/// ([`known_allow`]: every tied Table B `tee` target — every
/// operand, `Truncate`, or `Append` with `-a`; options `-a` / `--append`,
/// `-i` / `--ignore-interrupts`, `-p`, also bundled — a `Literal` in Table C
/// Scratch / OwnWorktree, none naming command-running config). When it
/// holds, the per-target classes are not computed.
fn tee_facts(rest: &[&str], ctx: &Ctx<'_>) -> TeeFacts {
    let targets = positional_operands(rest, &[]);
    let append = rest.iter().any(|t| *t == "-a" || *t == "--append");
    if known_allow("tee", &without_redirections(rest), ctx) {
        return TeeFacts {
            append,
            known_allow: true,
            no_targets: targets.is_empty(),
            classes: Vec::new(),
        };
    }
    let mut classes: Vec<String> = Vec::new();
    let mut add = |c: &str| {
        if !classes.iter().any(|x| x == c) {
            classes.push(c.to_string());
        }
    };
    if targets
        .iter()
        .any(|t| protected_path_block(ctx, "tee target", t).is_some())
    {
        add(class::PROTECTED);
    }
    let system: Vec<Decision> = targets
        .iter()
        .filter_map(|t| {
            // `tee` writes THROUGH a symlink: a target that is lexically a scratch
            // path but physically lands in a system directory is judged there.
            system_path_block("tee target", t, ctx)
                .or_else(|| system_landing_block(ctx, "tee target", t))
        })
        .collect();
    if system.iter().any(Decision::is_deny) {
        add(class::SYSTEM);
    }
    if system.iter().any(|d| !d.is_deny()) {
        add(class::SYSTEM_ASK);
    }
    // Ruling 2026-12-08: the main checkout is refused for a Bash write as it is
    // for the Write/Edit tools (docs/specs/blastguard-policy.md section 2).
    if targets
        .iter()
        .any(|t| crate::main_tree::refusal(ctx.scope, t, ctx.raw_base.as_deref(), false).is_some())
    {
        add(class::MAIN_TREE);
    }
    // Append and truncate alike (backlog 4c9b5b32 item 2: `tee {P}/hooks/hooks.json`
    // overwrote the main checkout's hook wiring unseen while `>` / `>>` / `tee -a` refused).
    let effect = if append {
        Effect::Append
    } else {
        Effect::Truncate
    };
    if command_running_config_target(rest, &targets, effect, ctx).is_some() {
        add(class::COMMAND_CONFIG);
    }
    if !append {
        for t in &targets {
            // Ruling 2026-12-08: an existing target is not harm in itself (the
            // Edit/Write tools overwrite it unasked; docs/specs/blastguard-policy.md
            // section 1). Only a target whose existence cannot be determined is
            // refused (cannot exclude -> Deny), as `existing`.
            if matches!(
                crate::reversible::probe(t, ctx.raw_base.as_deref()),
                crate::reversible::Recovery::Undetermined(_)
            ) {
                add(class::EXISTING);
            }
            // A glob word is not an absent target: the shell hands `tee` the
            // existing files it matches (S6-6, 2026-11-20). It is placed by the
            // literal-dir glob ruling (2026-11-19); Scratch / OwnWorktree keeps
            // the absent-probe class, any other placed class is an existing
            // target, an unplaceable glob is unknown.
            if has_unquoted_glob(t) {
                match glob_placement(rest, t, ctx) {
                    GlobPlacement::AllowCell => {}
                    GlobPlacement::Legacy => add(class::GLOB_PLACED),
                    GlobPlacement::Unresolved => add(class::GLOB_UNPLACED),
                }
            }
        }
    }
    TeeFacts {
        append,
        known_allow: false,
        no_targets: targets.is_empty(),
        classes,
    }
}

/// `rest` without the redirections the legacy tokens still carry
/// (`tee F > /dev/null`: `>` and `/dev/null`): a bare operator
/// ([`is_bare_redirect_op`]) and the token after it, and every other token
/// with a `<` / `>` ([`is_redirect_token`]: `2>&1`, `>/dev/null`). The AST
/// argv has no redirections, so only this list can tie. A quoted operand
/// that contains `>` is dropped too, and then the lengths differ and nothing
/// ties (not Known: the legacy verdict). The redirection itself is judged by
/// the redirect rules, not here.
fn without_redirections<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::with_capacity(rest.len());
    let mut skip_next = false;
    for t in rest {
        if std::mem::take(&mut skip_next) {
            continue;
        }
        if is_bare_redirect_op(t) {
            skip_next = true;
        } else if !is_redirect_token(t) {
            out.push(*t);
        }
    }
    out
}

/// How the new layer places one `tee` (or `>` redirect) target word that
/// has an unquoted glob metacharacter.
pub(super) enum GlobPlacement {
    /// A final-component glob under a literal directory
    /// (`judge::table_b::literal_dir_glob`, user ruling 2026-11-19) whose
    /// Table C class is Scratch / OwnWorktree, not naming command-running
    /// config: every file it can match is in an Allow cell.
    AllowCell,
    /// Placed, in any other class: judged as an existing target.
    Legacy,
    /// Not placed (a middle-component glob, an expansion, an untied
    /// command): which files it names is unknown.
    Unresolved,
}

/// See [`GlobPlacement`]. The tied `tee` target whose value is the word's
/// own spelling is the one `literal_dir_glob` placed (it returns the raw
/// word); when there is none the word was not placed.
fn glob_placement(rest: &[&str], word: &str, ctx: &Ctx<'_>) -> GlobPlacement {
    let Some(tied) = tied_b1_targets("tee", rest) else {
        return GlobPlacement::Unresolved;
    };
    let mut placed = false;
    for t in tied
        .iter()
        .filter(|t| matches!(&t.target, Value::Literal(v) if v == word))
    {
        placed = true;
        if !allow_cell(t.effect, &t.target, &t.cwd, ctx) {
            return GlobPlacement::Legacy;
        }
    }
    if placed {
        GlobPlacement::AllowCell
    } else {
        GlobPlacement::Unresolved
    }
}

/// [`GlobPlacement`] of a `>` redirect target `word` with an unquoted glob
/// metacharacter (backlog 2e704124). A redirect target carries no AST
/// [`super::ast`] `Word`, so the word is placed by the same literal-dir
/// glob predicate through [`super::ast::redirect_literal_dir_glob`]; the
/// cell is the one a `tee` glob is judged by ([`allow_cell`], `Truncate`).
pub(super) fn redirect_glob_placement(word: &str, ctx: &Ctx<'_>) -> GlobPlacement {
    let Some(glob) = super::ast::redirect_literal_dir_glob(word) else {
        return GlobPlacement::Unresolved;
    };
    if allow_cell(
        Effect::Truncate,
        &Value::Literal(glob),
        &legacy_cwd(ctx),
        ctx,
    ) {
        GlobPlacement::AllowCell
    } else {
        GlobPlacement::Legacy
    }
}

/// A Table C Scratch / OwnWorktree target that does not name command-running
/// config ([`names_command_running_config`]): the cell a glob keeps its
/// absent-probe Allow in.
fn allow_cell(effect: Effect, target: &Value, cwd: &Value, ctx: &Ctx<'_>) -> bool {
    let pctx = path_ctx(ctx);
    matches!(
        classify(effect, target, cwd, &pctx),
        PathClass::Scratch | PathClass::OwnWorktree
    ) && !names_command_running_config(target, cwd, &pctx)
}

/// The first `tee` target of `effect` (`-a` Append, else Truncate) that names
/// command-running configuration ([`names_command_running_config`]), as shown
/// in the reason. The targets are the AST's tied `tee` targets of that effect
/// (quote removal, same-line assignments resolved); when the command is not
/// tied, each legacy operand is read with one level of quoting removed
/// ([`first_shell_word`]), and a word with an expansion is `Undetermined` —
/// which the predicate answers as naming it (fail-closed).
fn command_running_config_target(
    rest: &[&str],
    legacy_targets: &[&str],
    effect: Effect,
    ctx: &Ctx<'_>,
) -> Option<String> {
    // A truncation's unplaceable target is already refused as `existing`, so it
    // is judged only where placed ([`names_command_running_config_if_placed`]).
    let names = |target: &Value, cwd: &Value| match effect {
        Effect::Append => appends_onto_config(target, cwd, ctx),
        _ => names_command_running_config_if_placed(target, cwd, &path_ctx(ctx)),
    };
    if let Some(tied) = physical::tee_targets(rest) {
        return tied
            .iter()
            .filter(|t| t.effect == effect)
            .find(|t| names(&t.target, &t.cwd))
            .map(|t| shown(&t.target));
    }
    let cwd = legacy_cwd(ctx);
    legacy_targets.iter().find_map(|raw| {
        let value = match first_shell_word(raw) {
            Some(w) if !raw.contains(['$', '`']) => Value::Literal(w),
            _ => Value::Undetermined(format!("`{raw}` is not determined by its text")),
        };
        names(&value, &cwd).then(|| (*raw).to_string())
    })
}

/// `true` when the already-dequoted operand `path` of an overwriting writer
/// (`dd of=`; backlog 4c9b5b32 item 14) names command-running configuration,
/// judged as a truncating `tee` target is
/// ([`names_command_running_config_if_placed`]: `..` spellings by their
/// landing, the own-checkout lift kept, undetermined counts as naming it).
///
/// Inside a `.git` directory the predicate's Table C Protected reads every
/// component as config; only a bare `.git` gitfile and the entries git never
/// executes ([`NON_EXECUTED_GIT_DIR_ENTRIES`], compared ignoring ASCII case,
/// `.` / empty components dropped) are let through: user ruling 2026-12-06
/// keeps an overwrite of `.git/HEAD` Allow (pinned in `s6_5_dd_retire_20261120`
/// `control_protected`), as are the files of a nested `modules/` / `worktrees/`
/// git dir other than its `config` / `config.worktree` and `hooks/**`. Everything else (`config`,
/// `hooks/**`, nested `config` / `hooks/**`,
/// unknown names) is judged by the predicate.
pub(super) fn overwrite_names_command_running_config(path: &str, ctx: &Ctx<'_>) -> bool {
    // A relative operand is placed at the command's own cwd (`cd {P} && dd
    // of=.git/...`; review F2 of 0.2.1758), never the hook process's cwd; with
    // no known base the carve-out below does not apply (restrictive).
    let abs = if path.starts_with('/') {
        Some(path.to_string())
    } else {
        ctx.raw_base
            .as_deref()
            .filter(|b| b.starts_with('/'))
            .map(|b| format!("{}/{path}", b.trim_end_matches('/')))
    };
    let spelled = abs.as_deref().unwrap_or("");
    let comps: Vec<&str> = spelled.split('/').collect();
    if let Some(i) = comps.iter().position(|c| c.eq_ignore_ascii_case(".git")) {
        // `.` / empty components name nothing; the FS is case-insensitive on
        // macOS, so names compare ignoring ASCII case (review F1 of 0.2.1748:
        // `.git/./modules/x/config`, `.git/MODULES/x/config` were Allow).
        let tail: Vec<&str> = comps[i + 1..]
            .iter()
            .copied()
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        let plain = tail.iter().all(|c| *c != ".." && !has_unquoted_glob(c));
        // Only an allowlist of git-dir entries git never executes is let
        // through (refs / logs named `config` or `hooks`: item 22); any other
        // tail is judged by the predicate (restrictive).
        // A nested git dir (`modules/<m>`, a module name may hold `/`;
        // `worktrees/<w>`) executes its `config` and `hooks/**` (item 19); its
        // other files (`.git/modules/x/HEAD`) are data.
        let nested = |first: &str| {
            first.eq_ignore_ascii_case("modules") || first.eq_ignore_ascii_case("worktrees")
        };
        let not_executed = tail.first().map_or(true, |first| {
            if nested(first) {
                !tail.iter().any(|c| c.eq_ignore_ascii_case("hooks"))
                    && !tail
                        .last()
                        // `config.worktree` is read as config under
                        // extensions.worktreeConfig (item 23).
                        .is_some_and(|c| {
                            c.eq_ignore_ascii_case("config")
                                || c.eq_ignore_ascii_case("config.worktree")
                        })
            } else {
                NON_EXECUTED_GIT_DIR_ENTRIES
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(first))
            }
        });
        // The carve-out holds only where the write physically lands on that same
        // entry: a symlink under an allowlisted entry (`.git/info/lnk -> ../config`,
        // item 25) lands elsewhere and goes to the predicate, as does a landing
        // that cannot be resolved (restrictive).
        if abs.is_some() && plain && not_executed && lands_as_spelled(&comps[..=i], &tail, spelled)
        {
            return false;
        }
    }
    names_command_running_config_if_placed(
        &Value::Literal(path.to_string()),
        &legacy_cwd(ctx),
        &path_ctx(ctx),
    )
}

/// True when `path` (spelled as the git dir `git_dir` + `tail`) physically
/// lands on `<canonical git_dir>/<tail>`: no symlink below the git dir moves
/// it. `path` must be absolute (the caller places a relative operand at the
/// command's cwd). A final component that does not exist at all is judged by
/// its parent; an existing leaf, a dangling symlink included, must resolve.
/// Any other resolution error is `false` (undetermined, restrictive; CLAUDE.md
/// section 3). Hard links are invisible to this check (known limit).
fn lands_as_spelled(git_dir: &[&str], tail: &[&str], path: &str) -> bool {
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};
    let Ok(git_real) = std::fs::canonicalize(git_dir.join("/")) else {
        return false;
    };
    let mut expected = git_real.clone();
    expected.extend(tail);
    let real: PathBuf = match std::fs::symlink_metadata(path) {
        // The leaf exists (a symlink too, dangling included: review F1 of
        // 0.2.1758): it must resolve, or the landing is undetermined.
        Ok(_) => match std::fs::canonicalize(path) {
            Ok(r) => r,
            Err(_) => return false,
        },
        Err(e) if e.kind() == ErrorKind::NotFound => {
            let p = Path::new(path);
            let (Some(parent), Some(name)) = (p.parent(), p.file_name()) else {
                return false;
            };
            match std::fs::canonicalize(parent) {
                Ok(r) => r.join(name),
                Err(e) if e.kind() == ErrorKind::NotFound => return true,
                Err(_) => return false,
            }
        }
        Err(_) => return false,
    };
    real == expected
}

/// Git-dir entries git reads as data, never as configuration or a program
/// ([`overwrite_names_command_running_config`]; user ruling 2026-12-06 keeps
/// overwriting `.git/HEAD` Allow).
const NON_EXECUTED_GIT_DIR_ENTRIES: &[&str] = &[
    "HEAD",
    "ORIG_HEAD",
    "FETCH_HEAD",
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "COMMIT_EDITMSG",
    "MERGE_MSG",
    "SQUASH_MSG",
    "index",
    "packed-refs",
    "description",
    "shallow",
    "refs",
    "logs",
    "objects",
    "info",
];

/// `true` when the placed redirect target `path` names command-running
/// configuration ([`names_command_running_config`]); for rule 2 (`>`) and
/// rule 2b (`>>` / `&>>`) in `detect_bash`: an overwrite is never looser
/// than an append (backlog 2e704124); which names count in the session's
/// own checkout is the predicate's (user ruling 2026-11-20). Judged on
/// the name the kernel opens ([`super::redirect::dequoted_redirect_word`]);
/// a word that cannot be dequoted counts as naming it (fail-closed).
pub(super) fn redirect_names_command_running_config(path: &str, ctx: &Ctx<'_>) -> bool {
    match super::redirect::dequoted_redirect_word(path) {
        harness_core::verdict::Determination::Known(name) => {
            appends_onto_config(&Value::Literal(name), &legacy_cwd(ctx), ctx)
        }
        harness_core::verdict::Determination::Undetermined(_) => true,
    }
}

/// [`names_command_running_config`] (fail-closed: unplaceable is `true`),
/// except for a relative `Literal` with no `..` when the session has no
/// known cwd at all: that spelling is judged lexically
/// ([`spelling_names_command_running_config`]), as
/// `protected::protected_path_lexical_block` judges it — the legacy layer
/// places such a target nowhere and keeps its own verdict for it.
fn appends_onto_config(target: &Value, cwd: &Value, ctx: &Ctx<'_>) -> bool {
    let pctx = path_ctx(ctx);
    match target {
        Value::Literal(t)
            if !t.starts_with('/')
                && ctx.raw_base.is_none()
                && ctx.scope.session_cwd().is_none()
                && !t.split('/').any(|c| c == "..") =>
        {
            spelling_names_command_running_config(t, &pctx)
        }
        _ => names_command_running_config(target, cwd, &pctx),
    }
}

/// The legacy layer's base for a relative target (`Ctx::raw_base`).
fn legacy_cwd(ctx: &Ctx<'_>) -> Value {
    ctx.raw_base.as_deref().map_or_else(
        || Value::Undetermined("no session cwd".into()),
        |b| Value::Literal(b.to_string()),
    )
}

fn shown(v: &Value) -> String {
    match v {
        Value::Literal(s) => s.clone(),
        Value::Undetermined(why) => format!("an undetermined target: {why}"),
    }
}

fn path_ctx<'a>(ctx: &Ctx<'a>) -> PathCtx<'a> {
    PathCtx {
        scope: ctx.scope,
        hook_cwd: ctx.scope.session_cwd(),
        legacy: None,
    }
}
