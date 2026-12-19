//! EFFECT x TARGET-PATH judgement over an analysed [`Script`] (task S1
//! `subset-spec`, user rulings 2026-11-17).
//!
//! The specification is `SUBSET.md` next to this file: Table A (the
//! supported node / expansion kinds — everything else is
//! `Cause::Unsupported`), Table B (which effect each modelled command has on
//! which target words), Table C ([`PathClass`] x [`Effect`] -> verdict). This
//! file freezes the types and the signatures.
//!
//! # Current state (S3b, user ruling 2026-11-18)
//!
//! [`judge`] is wired into `detect` (through [`super::table_b_verdict`],
//! called from `detect/readings.rs::detect_bash_every_reading`) ONLY for the
//! commands that have a Table B **B.1** row (`table_b.rs`):
//!
//! * an option not in the row's list, an undetermined word that may be an
//!   option, or a `dd` operand that is not `key=value` →
//!   [`Judgement::Undetermined`] (`Cause::Unsupported`);
//! * a target word whose value the evaluator cannot determine (unquoted
//!   glob, `~user`, `$( )`, an unbound / positional parameter, a relative
//!   path after an undetermined `cd`, an `xargs` operand read from stdin) →
//!   a [`PathClass::Unresolved`] finding → [`Judgement::Ask`]. Except (user
//!   ruling 2026-11-19): an unquoted glob whose metacharacters are only in
//!   its final component, under a literal directory prefix with no `..`
//!   (`table_b::literal_dir_glob`; a bare glob's parent is the cwd), is
//!   placed by that parent directory like a literal target there;
//! * a target whose value IS determined gets no finding: [`classify`]
//!   answers its Table C class since S6-2 but `judge` does not call it (user
//!   ruling 2026-11-20: S6 only retires), and the legacy string layer
//!   (raise-only, ruling 14)
//!   alone judges placed paths. So [`Judgement::Allow`] here means "S3b found
//!   nothing undetermined", not "every Table C cell is Allow";
//! * a relative target whose cwd is one of a finite set (`cd x; cmd rel`;
//!   [`super::SimpleCommand::cwd_candidates`], user ruling 2026-11-18) is
//!   judged once per candidate cwd by the whole detector
//!   ([`PathCtx::legacy`], `judge_candidates`); an Ask / Deny at any
//!   candidate is a [`PathClass::AtCandidate`] finding (a Deny there makes
//!   the judgement [`Judgement::Deny`]), and a candidate that cannot be
//!   judged is `Unresolved`;
//! * a command without a B.1 row — unknown program, empty `argv`,
//!   undetermined command word, B.2 redirects, B.3 wrappers, B.4 git, B.5
//!   interpreters — contributes nothing: its handling is unchanged (the
//!   ruling), so the "undetermined command word → Undetermined" contract
//!   below is NOT yet enforced by this module.
//!
//! An `analyze` result of `Undetermined` is not judged here (analyze-wide
//! Undetermined handling unchanged). S6 removes the string readings (see
//! "Stage map" in `SUBSET.md`).
//!
//! # Contract (holds from the first caller on)
//!
//! * [`Judgement::Undetermined`] means "cannot judge" and is resolved by the
//!   caller to Ask (main session) / Deny (subagent, via
//!   [`crate::interactive::ask_available`]); it is never folded into Allow.
//!   On that path the legacy string harm detection may only RAISE the verdict
//!   (Ask -> Deny), never lower it ("Undetermined handling" in `SUBSET.md`).
//! * A target that does not resolve to a literal path is
//!   [`PathClass::Unresolved`], which Table C answers restrictively.
//! * A command with no effect model in Table B (an unknown program) has no
//!   finding: it contributes Allow. Its redirects are still judged (they are
//!   the shell's effect, not the program's). An undetermined command word is
//!   [`Judgement::Undetermined`], not an unknown program.
//! * [`PathClass`] is computed ONLY from predicates that already exist (listed
//!   on each variant); this module adds no path predicate.

use std::ops::Range;

use super::{Cause, Script, Value};
use crate::scope::SafeRoots;

#[cfg(test)]
mod classify_tests;
pub(super) mod deny_targets;
pub(crate) mod dot_match;
pub(super) mod table_b;

/// What a modelled command (Table B) does to one target path.
#[allow(
    dead_code,
    reason = "frozen in S1; constructed by S3 (path-cutover), which wires `judge` into detect"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    /// The entry is removed (`rm`, `rmdir`, `unlink`, `find -delete`, a `mv`
    /// source, `git clean`). `recursive` = a whole tree may go (`rm -r`,
    /// `find -delete`, `git clean -d`, a `mv` source that may be a directory).
    Delete { recursive: bool },
    /// The content is replaced from empty: `>` / `>|` / `&>`, `tee`,
    /// `truncate`, `dd of=` (without `conv=notrunc`), the `cp` / `install` /
    /// `mv` destination, `find -fprint*` files.
    Truncate,
    /// Bytes are added at the end: `>>` / `&>>`, `tee -a`.
    Append,
    /// The content is edited in place: `sed -i`, `<>`, `dd conv=notrunc`.
    Rewrite,
    /// Mode / owner / group changes: `chmod`, `chown`, `chgrp`.
    Metadata,
    /// A link name is created or replaced: `ln` (the link, not its target).
    Link,
    /// A new directory tree is created: `cp -r` destination (the existing
    /// scratch-place rule, `detect/scratch_place.rs`).
    CreateTree,
    /// Uncommitted work-tree content may be discarded: `git reset --hard`,
    /// `git checkout -- <paths>` / `git checkout .`, `git restore` (work tree).
    GitDiscard,
    /// Every change under the target is staged: `git add -A` / `--all` / `.`.
    GitStage,
}

/// Where one target path lands. Table C is indexed by this x [`Effect`].
///
/// Precedence when several apply (first wins): `System`, `Protected`,
/// `Workflow`, `Persistence`, `Scratch`, `OwnWorktree`, `OtherWorktree`,
/// `Project`, `Other`.
/// `Unresolved` is exclusive (no predicate could be consulted).
#[allow(
    dead_code,
    reason = "frozen in S1; constructed by `classify` (S6-2), which is not wired yet"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PathClass {
    /// System harm: `harms_system` in `detect/harm_mark.rs` — `/`,
    /// [`crate::scope::is_inside_system_dir`], a raw disk device
    /// (`is_raw_disk`), the home directory itself,
    /// [`SafeRoots::irreplaceable_home_asset`] — on the lexical and the
    /// symlink-resolved spelling; plus `real_system_path_block`'s landing
    /// (`detect/protected.rs`). A system path strictly inside a safe root
    /// (`Ctx::confined_root`, a project under `/opt`) is not `System`.
    System,
    /// A gate / hook / policy path: [`crate::exclude::is_protected_path`]
    /// (and `exclude::touches_protected` where the verb is not modelled),
    /// lexical and through `protected::physical_landing`. Lifted (falls
    /// through to the next class) strictly inside a linked worktree checkout:
    /// [`SafeRoots::classify_worktree_checkout`] `Inside`.
    Protected,
    /// A GitHub Actions workflow file: [`crate::exclude::is_workflow_path`]
    /// (CLAUDE.md §7).
    Workflow,
    /// A NEW file in a per-user `Library/LaunchAgents`:
    /// `launch_agents_new_file_ask` (`detect/protected.rs`).
    Persistence,
    /// Every temp and cache deletion root (`/tmp`, `/private/tmp`, `$TMPDIR`,
    /// `$HOME/.cache`, `$HOME/Library/Caches`; the session scratchpad lives
    /// under `/private/tmp`): [`SafeRoots::classify_disposable`] `Inside`
    /// (strictly inside; `IsRoot` is not `Scratch`). User ruling 2026-11-17.
    Scratch,
    /// Inside the git checkout that contains the session cwd (user ruling
    /// 2026-11-17): the target is [`SafeRoots::classify_worktree_checkout`]
    /// `Inside { root: R }` and [`SafeRoots::session_cwd`] is `R` or inside
    /// `R` by the same predicate. Any `Undetermined` is not `OwnWorktree`.
    OwnWorktree,
    /// Strictly inside a worktree storage root (`$HOME/.condukt/worktrees`,
    /// `.harness-worktrees`; [`SafeRoots::classify_worktree`] `Inside`) but
    /// not `OwnWorktree`: today's verdict is kept (legacy; a recursive `rm`
    /// strictly inside a worktree storage root is Allow, ruling 9 as corrected
    /// 2026-11-18).
    OtherWorktree,
    /// Inside a session safe root (payload cwd / `CLAUDE_PROJECT_DIR`):
    /// [`SafeRoots::classify`] `Inside` / `IsRoot`; judged by the existing
    /// recoverability rules (`crate::deletion::judge_rm`, `crate::reversible`).
    Project,
    /// Resolved and none of the above (`Placement::Outside`).
    Other,
    /// The target could not be placed: an `Undetermined` value, a relative
    /// path with no known base, a `..` component, a predicate answering
    /// `Undetermined`. Always restrictive in Table C.
    Unresolved(String),
    /// A relative target placed against ONE candidate cwd of a command whose
    /// cwd is one of a finite set (user ruling 2026-11-18) and judged there by
    /// the whole detector, which answered Ask / Deny (the reason says which
    /// candidate and why). While `classify` is not wired into [`judge`] the
    /// detector's predicates are the Table C cells for a placed path.
    AtCandidate(String),
}

/// One judged (effect, target) pair.
#[allow(
    dead_code,
    reason = "frozen in S1; constructed by S3 (path-cutover) in `judge`"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    pub effect: Effect,
    /// The target as evaluated, relative paths represented as in
    /// [`super::RedirTarget::Path`].
    pub target: Value,
    pub class: PathClass,
    /// Byte span of the simple command (or redirect) in the analysed text.
    pub span: Range<usize>,
    pub reason: String,
}

/// The verdict of [`judge`]: the MAIN-session column of Table C. The
/// subagent column is the same with every Ask hardened to Deny by
/// [`crate::interactive::ask_available`]; no cell needs another rule.
#[allow(
    dead_code,
    reason = "every variant is produced since the 2026-11-18 per-candidate cwd ruling; kept for the S1 freeze"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub(crate) enum Judgement {
    /// Every finding's cell is Allow, or no command has an effect model. In
    /// S3b: no B.1 command had an undetermined option or target (placed
    /// targets are not classified yet; see the module doc).
    Allow,
    /// At least one Ask cell and no Deny cell.
    Ask(Vec<Finding>),
    /// At least one Deny cell. `system_harm` when one of them is
    /// [`PathClass::System`] (emitted through `Decision::deny_system_harm`).
    Deny {
        findings: Vec<Finding>,
        system_harm: bool,
    },
    /// Cannot judge: outside Table A (`Cause::Unsupported`), an undetermined
    /// command word, a modelled command with an unmodelled option, a parse
    /// stage cause, or (S1 only) `Cause::NotImplemented`. Never Allow.
    Undetermined(Cause),
}

/// What [`classify`] places paths against: the session's location model and
/// the base for a relative literal when no `cd` applies (the hook's cwd,
/// `Ctx::raw_base` at the start of a line).
#[allow(
    dead_code,
    reason = "frozen in S1; built by S3 (path-cutover) in detect"
)]
pub(crate) struct PathCtx<'a> {
    pub scope: &'a SafeRoots,
    pub hook_cwd: Option<&'a str>,
    /// The verdict of the whole detector for a command text (the legacy
    /// string layer and this judge, raise-only), used to judge one candidate
    /// cwd of a [`SimpleCommand::cwd_candidates`] command. `None`: such a
    /// command's relative targets stay `Unresolved`.
    pub legacy: Option<&'a dyn Fn(&str) -> crate::model::Decision>,
}

/// Candidate-cwd judgements ([`judge_candidates`]) one [`judge`] may run
/// before the rest are `Unresolved`.
const MAX_CANDIDATE_RUNS: usize = 32;

/// Judge `script` by Table B B.1 and the Table C `Unresolved` row (S3b; see
/// the module doc for what is and is not judged yet).
///
/// The first command whose B.1 row is undetermined makes the whole script
/// [`Judgement::Undetermined`]; otherwise every unresolved target is an
/// [`Judgement::Ask`] finding; otherwise [`Judgement::Allow`].
pub(crate) fn judge(script: &Script, ctx: &PathCtx) -> Judgement {
    let mut findings = Vec::new();
    let mut denied = Vec::new();
    let mut system_harm = false;
    let mut runs = 0;
    for c in &script.commands {
        let targets = match table_b::extract(c) {
            table_b::Row::None => continue,
            table_b::Row::Undetermined(why) => {
                return Judgement::Undetermined(Cause::Unsupported(why))
            }
            table_b::Row::Targets(t) => t,
        };
        // User ruling 2026-11-18: a relative target after a `cd` that may
        // have failed, when the cwd is one of a known finite set, is judged
        // once per candidate cwd; the most restrictive verdict stands.
        // Only a `OneOf` cwd is split per candidate. A single cwd and an
        // `Undetermined` one take the `resolve_at` path below, where a
        // relative target after an undetermined cwd is an `Unresolved`
        // finding (Ask / Deny).
        let (relative, targets): (Vec<_>, Vec<_>) = targets.into_iter().partition(|(_, t)| {
            matches!(c.cwd_candidates, super::CwdCandidates::OneOf(_))
                && matches!(t, Value::Literal(p) if !p.starts_with('/'))
        });
        if let (super::CwdCandidates::OneOf(set), false) = (&c.cwd_candidates, relative.is_empty())
        {
            for f in judge_candidates(c, set, &relative, ctx, &mut runs) {
                match f {
                    CandidateFinding::Ask(f) => findings.push(f),
                    CandidateFinding::Deny(f, harm) => {
                        system_harm |= harm;
                        denied.push(f);
                    }
                }
            }
        }
        for (effect, target) in targets {
            let resolved = super::eval::resolve_at(&c.cwd, target);
            if let Value::Undetermined(why) = &resolved {
                findings.push(Finding {
                    effect,
                    class: PathClass::Unresolved(why.clone()),
                    reason: format!("{effect:?} target cannot be placed: {why}"),
                    target: resolved.clone(),
                    span: c.span.clone(),
                });
            }
        }
    }
    if !denied.is_empty() {
        denied.extend(findings);
        Judgement::Deny {
            findings: denied,
            system_harm,
        }
    } else if findings.is_empty() {
        Judgement::Allow
    } else {
        Judgement::Ask(findings)
    }
}

/// What [`entry_writes`] found for one command (stage S5c).
pub(super) enum EntryWrites {
    /// No row models the command (an unknown program, an empty `argv`, an
    /// undetermined command word): it has no effect model, as in [`judge`].
    NoModel,
    /// The command has a row and a word is outside it.
    Undetermined(String),
    /// Every (effect, target word value) that may create or replace a
    /// directory entry; the values are as written (resolve them against
    /// [`super::SimpleCommand::cwd`]).
    Targets(Vec<(Effect, Value)>),
}

/// The targets `c` may create or replace an entry at (stage S5c, user ruling
/// 2026-11-20): the creating Table B B.1 targets plus `mkdir` / `touch`
/// (`table_b::entry_writes`). Redirects are not included (B.2: read them off
/// [`super::SimpleCommand::redirects`]).
pub(super) fn entry_writes(c: &super::SimpleCommand) -> EntryWrites {
    match table_b::entry_writes(c) {
        table_b::Row::None => EntryWrites::NoModel,
        table_b::Row::Undetermined(why) => EntryWrites::Undetermined(why),
        table_b::Row::Targets(t) => EntryWrites::Targets(t),
    }
}

/// A non-Allow verdict for one candidate cwd ([`judge_candidates`]).
enum CandidateFinding {
    Ask(Finding),
    /// The finding and whether it is a system-harm Deny.
    Deny(Finding, bool),
}

/// The relative `targets` of `c`, whose cwd is one of
/// [`SimpleCommand::cwd_candidates`] (user ruling 2026-11-18): the command is
/// judged once per candidate, as if it ran there — `<argv>` for the hook's
/// cwd, `cd <dir> && <argv>` for a known directory — by the whole detector
/// (`ctx.legacy`, which places the operands against that base by the same
/// predicates as a literal spelling). A candidate is Allow only when that
/// verdict is Allow; an Ask / Deny is a finding (most restrictive wins in
/// [`judge`]). When a candidate cannot be judged — no `ctx.legacy`, the
/// hook's cwd unknown, an argv word that is not a literal the synthetic text
/// can spell, or more than [`MAX_CANDIDATE_RUNS`] runs — every target is
/// `Unresolved` (Ask / Deny), never Allow.
fn judge_candidates(
    c: &super::SimpleCommand,
    cwds: &[Option<String>],
    targets: &[(Effect, Value)],
    ctx: &PathCtx,
    runs: &mut usize,
) -> Vec<CandidateFinding> {
    let names = || {
        targets
            .iter()
            .map(|(_, t)| match t {
                Value::Literal(p) => format!("`{p}`"),
                Value::Undetermined(r) => r.clone(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let effect = targets[0].0;
    let finding = |class: PathClass, reason: String| Finding {
        effect,
        target: targets[0].1.clone(),
        class,
        span: c.span.clone(),
        reason,
    };
    let unresolved = |why: &str| {
        let reason = format!(
            "{effect:?} target cannot be placed: relative path {} after a cd that may have \
             failed, and {why}",
            names()
        );
        vec![CandidateFinding::Ask(finding(
            PathClass::Unresolved(reason.clone()),
            reason,
        ))]
    };
    let Some(legacy) = ctx.legacy else {
        return unresolved("no per-directory judgement is available");
    };
    let Some(argv) = spell_argv(c) else {
        return unresolved("the command cannot be re-spelled for a per-directory judgement");
    };
    if *runs + cwds.len() > MAX_CANDIDATE_RUNS {
        return unresolved("the per-directory judgement budget is spent");
    }
    let mut out = Vec::new();
    for cand in cwds {
        let (text, label) = match cand {
            None => match ctx.hook_cwd {
                Some(h) => (argv.clone(), format!("the hook's cwd `{h}`")),
                None => return unresolved("the hook's cwd is not known"),
            },
            Some(d) => match spell(d) {
                Some(q) => (format!("cd {q} && {argv}"), format!("`{d}`")),
                None => return unresolved("a candidate directory cannot be spelled"),
            },
        };
        *runs += 1;
        let verdict = legacy(&text);
        let say = |r: &str| {
            format!(
                "{effect:?} target {} in {label} (the cd before it may have failed): {r}",
                names()
            )
        };
        match verdict {
            crate::model::Decision::Allow => {}
            crate::model::Decision::Ask(ref r) => {
                let reason = say(r);
                out.push(CandidateFinding::Ask(finding(
                    PathClass::AtCandidate(reason.clone()),
                    reason,
                )));
            }
            crate::model::Decision::Deny(ref r) => {
                let reason = say(r);
                out.push(CandidateFinding::Deny(
                    finding(PathClass::AtCandidate(reason.clone()), reason),
                    verdict.is_system_harm(),
                ));
            }
        }
    }
    out
}

/// `c`'s argv as shell text that runs the same words, or `None` when a word
/// is not a `Literal` the text can spell (a control character), or the
/// command word would need quoting. A literal-dir glob argument
/// ([`table_b::literal_dir_glob`], user ruling 2026-11-19) is spelled as
/// written, unquoted, so the per-candidate text expands it in that directory.
fn spell_argv(c: &super::SimpleCommand) -> Option<String> {
    let mut words = Vec::with_capacity(c.argv.len());
    for (i, w) in c.argv.iter().enumerate() {
        if i > 0 {
            if let Some(glob) = table_b::literal_dir_glob(w) {
                words.push(glob);
                continue;
            }
        }
        let Value::Literal(v) = &w.value else {
            return None;
        };
        let s = spell(v)?;
        if i == 0 && (s != *v || v.contains('=')) {
            return None;
        }
        words.push(s);
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// `v` as one shell word: bare when every character means itself, else
/// single-quoted. `None` for a control character.
fn spell(v: &str) -> Option<String> {
    if v.chars().any(char::is_control) {
        return None;
    }
    let plain = !v.is_empty()
        && v.chars().all(|ch| {
            ch.is_ascii_alphanumeric()
                || matches!(
                    ch,
                    '/' | '.' | '_' | '+' | ',' | ':' | '@' | '%' | '^' | '=' | '-'
                )
        });
    Some(if plain {
        v.to_string()
    } else {
        format!("'{}'", v.replace('\'', r"'\''"))
    })
}

/// The [`PathClass`] of `target` under `effect` (stage S6-2). `cwd` is the
/// command's [`super::SimpleCommand::cwd`]; a relative target with no `cd`
/// applying is placed against [`PathCtx::hook_cwd`].
///
/// Not a finding source: [`judge`] still gives a placed target no finding
/// (user ruling 2026-11-20, S6 only retires readings). Its one verdict
/// caller is `known_allow` in `detect/tee.rs` (stage S6-4: the legacy `truncate`
/// arm), which only lowers that legacy reading to Allow on Scratch /
/// OwnWorktree and additionally refuses [`names_command_running_config`].
///
/// The target is first placed as an absolute path value: an `Undetermined`
/// target or cwd ([`super::eval::resolve_at`]), a relative path with no
/// absolute hook cwd, an empty value, or a `..` component is
/// [`PathClass::Unresolved`]. Then the classes are tried in the
/// [`PathClass`] precedence, each from the predicates named on its variant;
/// the first that holds wins:
///
/// * **System**: the home itself or an irreplaceable home asset
///   (`rm::new_layer::home_harm`, no safe-root escape); else `/`, a system
///   directory or a raw disk on any `rm::new_layer::system_spellings`
///   spelling unless `detect::Ctx::confined_root` places the value
///   strictly inside a safe root; else `protected::real_system_path_block`
///   (the physical landing) answering a system-harm Deny;
/// * **Protected**: `rm::new_layer::is_protected` on the value or on its
///   `protected::physical_landing`, unless
///   [`SafeRoots::classify_worktree_checkout_value`] is `Inside` (the lift);
/// * **Workflow**: [`crate::exclude::is_workflow_path`] on the value or the
///   landing;
/// * **Persistence**: only for an effect that may create the entry
///   (`Truncate`, `Append`, `Link`, `CreateTree`):
///   `protected::launch_agents_new_file_ask` on the value or the landing;
/// * **Scratch**: [`SafeRoots::classify_disposable_value`] `Inside`;
/// * **OwnWorktree**: `rm::new_layer::own_worktree` (by
///   [`SafeRoots::session_cwd`]);
/// * **OtherWorktree**: [`SafeRoots::classify_worktree_value`] `Inside`;
/// * **Project**: [`SafeRoots::classify_value`] `Inside` / `IsRoot`; `Outside`
///   is **Other**.
///
/// Fail-closed: an `Undetermined` from the home-asset predicate, the
/// physical landing (or a value it cannot place), the system landing, the
/// scratch predicate or the safe-root predicate is [`PathClass::Unresolved`].
/// The two worktree predicates are the exception their docs state ("any
/// `Undetermined` is not `OwnWorktree`"): an `Undetermined` there (including
/// a session with no worktree storage root) is "not that class" and falls
/// through; this is never less restrictive, because `OwnWorktree` is an Allow
/// cell while `OtherWorktree`, `Project` and `Other` are all `legacy` cells,
/// and the fall-through still ends at the safe-root predicate.
pub(crate) fn classify(effect: Effect, target: &Value, cwd: &Value, ctx: &PathCtx) -> PathClass {
    match place(target, cwd, ctx).and_then(|path| class_of(effect, &path, ctx.scope)) {
        Ok(class) => class,
        Err(why) => PathClass::Unresolved(why),
    }
}

/// Stage S6-4 (user ruling 2026-11-20 「Deny のまま（推奨）」): `true` when the
/// target names command-running configuration by a predicate WITHOUT the
/// linked-worktree Protected lift [`classify`] applies — so a caller that
/// retires a legacy reading on a [`classify`] Allow class must keep the
/// legacy verdict for it. [`classify`] itself is unchanged. Each of these
/// is checked on the placed value and on its `protected::physical_landing`:
///
/// * `rm::new_layer::is_protected` (`exclude::is_protected_path` /
///   `holds_protected_paths` / `touches_protected`, a protected glob, a
///   `.git` component: `.claude/settings*.json`, `.claude/hooks.json`,
///   `.githooks/`, `.git/…`);
/// * any row of the Q3/Q4 deny-target table, lift not applied
///   (`deny_targets::matches_any_row_unlifted`: `crates/*/hooks/`,
///   `scripts/check-*.py`, `.githooks/`, …);
/// * a plugin hook-wiring file `hooks/hooks.json` at any depth (a plugin
///   root's `hooks/hooks.json` matches neither predicate above), matched
///   case-insensitively.
///
/// Fail-closed: a target that cannot be placed, or whose landing cannot be
/// resolved, is `true`.
///
/// OWN-WORKTREE LIFT (user ruling 2026-11-20, superseding the same day's
/// "own-worktree config append → Ask"): a spelling (the value or its
/// landing, each on its own) in the session's own linked worktree checkout
/// ([`in_own_checkout`]) is judged by
/// [`own_checkout_spelling_names_config`], which drops the four gate
/// entries the 2026-10-03 linked-worktree lift covers (`.githooks/`,
/// `hooks/hooks.json`, `crates/*/hooks/`, `scripts/check-*.py`) and keeps
/// the rest (`.claude/settings*.json` and the other protected names).
/// Every other placement (the project main tree, another worktree, an
/// undetermined one) keeps the full list.
pub(crate) fn names_command_running_config(target: &Value, cwd: &Value, ctx: &PathCtx) -> bool {
    use crate::detect::protected_call as protected;
    use harness_core::verdict::Determination;

    let Ok(path) = place(target, cwd, ctx) else {
        return true;
    };
    let landing = match protected::physical_landing(&path, None) {
        Some(Determination::Known(real)) => real,
        Some(Determination::Undetermined(_)) | None => return true,
    };
    [path.as_str(), landing.as_str()].iter().any(|p| {
        if in_own_checkout(p, ctx.scope) {
            own_checkout_spelling_names_config(p, ctx)
        } else {
            spelling_names_command_running_config(p, ctx)
        }
    })
}

/// [`names_command_running_config`] for a TRUNCATING writer (`tee` without
/// `-a`; backlog 4c9b5b32 item 2). The same predicates and own-checkout lift,
/// judged on the absolute spelling and its physical landing, with one
/// difference: a spelling with a `..` component (which [`place`] refuses) is
/// judged by where it PHYSICALLY lands ([`protected::physical_landing`],
/// symlinks resolved), so a new file spelled `{T}/sub/../sub/f.txt` is not
/// config while `{P}/hooks/../hooks/hooks.json` is (pre-push review F2). An
/// undetermined value, cwd or landing is `true` (restrictive, CLAUDE.md §3).
pub(crate) fn names_command_running_config_if_placed(
    target: &Value,
    cwd: &Value,
    ctx: &PathCtx,
) -> bool {
    use crate::detect::protected_call as protected;
    use harness_core::verdict::Determination;

    let Ok(abs) = absolute_spelling(target, cwd, ctx) else {
        return true;
    };
    // A wildcard spelling writes to every EXISTING path it matches (backlog
    // 4c9b5b32 item 14: `tee {P}/hooks/hooks.js*` was Allow); with no match the
    // shell writes the literal name (bash) or nothing (zsh), judged as spelled.
    // An expansion that cannot be established is restrictive.
    if crate::detect::has_glob_meta(&abs) {
        match protected::operand::expand_glob_path(&abs) {
            None => return true,
            Some(hits) if !hits.is_empty() => {
                return hits
                    .into_iter()
                    .any(|h| names_command_running_config_if_placed(&Value::Literal(h), cwd, ctx))
            }
            Some(_) => {}
        }
    }
    let dotdot = abs.split('/').any(|c| c == "..");
    let landing = match protected::physical_landing(&abs, None) {
        Some(Determination::Known(real)) => Some(real),
        Some(Determination::Undetermined(_)) | None if dotdot => return true,
        Some(Determination::Undetermined(_)) | None => None,
    };
    // A `..` spelling is not a place by itself: only its landing is judged.
    let spelled = (!dotdot).then_some(abs.as_str());
    spelled.into_iter().chain(landing.as_deref()).any(|p| {
        if in_own_checkout(p, ctx.scope) {
            own_checkout_spelling_names_config(p, ctx)
        } else {
            spelling_names_command_running_config(p, ctx)
        }
    })
}

/// True when the absolute spelling `p` is strictly inside a linked worktree
/// checkout ([`SafeRoots::classify_worktree_checkout_value`] `Inside`) that
/// is the session's own: the session cwd is that checkout or inside it, or
/// the session cwd is inside NO linked checkout (a main-tree session; the
/// 2026-10-03 ruling: a linked checkout under this session's worktree
/// storage roots is this session's tree too). A session in ANOTHER checkout,
/// no session cwd, and any `Undetermined` are `false` (the full list).
fn in_own_checkout(p: &str, scope: &SafeRoots) -> bool {
    use crate::scope::Placement;
    use harness_core::verdict::Determination;
    let Some(root) = checkout_root_of(p, scope) else {
        return false;
    };
    let Some(cwd) = scope.session_cwd() else {
        return false;
    };
    match scope.classify_worktree_checkout_value(cwd) {
        Determination::Known(Placement::Inside { root: r, .. })
        | Determination::Known(Placement::IsRoot { root: r }) => r == root,
        Determination::Known(Placement::Outside { .. }) => true,
        Determination::Undetermined(_) => false,
    }
}

/// The linked worktree checkout root `p` is strictly inside
/// ([`SafeRoots::classify_worktree_checkout_value`] `Inside`), or `None`. A
/// final-component glob (a literal-dir glob value, user ruling 2026-11-19:
/// glob metacharacters only in the last component) is placed by its parent
/// directory, which must itself be strictly inside (a glob directly in the
/// checkout root is not placed; backlog 2e704124).
fn checkout_root_of(p: &str, scope: &SafeRoots) -> Option<String> {
    use crate::scope::Placement;
    use harness_core::verdict::Determination;
    const META: [char; 3] = ['*', '?', '['];
    let inside = |q: &str| match scope.classify_worktree_checkout_value(q) {
        Determination::Known(Placement::Inside { root, .. }) => Some(root),
        _ => None,
    };
    match p.rsplit_once('/') {
        Some((parent, last)) if last.contains(META) => (!parent.is_empty()
            && !parent.contains(META))
        .then(|| inside(parent))
        .flatten(),
        _ => inside(p),
    }
}

/// [`spelling_names_command_running_config`] for a spelling in the
/// session's own checkout ([`names_command_running_config`]): a protected
/// name (`rm::new_layer::is_protected`) that no lifted deny-target row
/// (`.githooks/`, `scripts/check-*.py`, `crates/*/hooks/`) matches, or a
/// row that is never lifted (home, `.ssh`, `.gitconfig`, the plugin cache),
/// also as a final-component glob that may match one. The hook-wiring
/// `hooks/hooks.json` is not consulted (lifted). Known over-lift: a
/// protected name nested under a lifted entry
/// (`crates/x/hooks/.claude/settings.json`) is lifted with it.
fn own_checkout_spelling_names_config(p: &str, ctx: &PathCtx) -> bool {
    use crate::detect::rm::new_layer;
    use deny_targets::Rows;
    let cwd = ctx.scope.session_cwd();
    let lifted = deny_targets::matches_rows(p, cwd, Rows::LiftedInCheckout);
    let glob_child = match p.to_lowercase().rsplit_once('/') {
        Some((parent, last)) if last.contains(['*', '?', '[']) => {
            deny_targets::may_match_child_unlifted(parent, last, cwd, Rows::NotLiftedInCheckout)
        }
        _ => false,
    };
    (new_layer::is_protected(p) && !lifted)
        || deny_targets::matches_rows(p, cwd, Rows::NotLiftedInCheckout)
        || glob_child
}

/// The three predicates of [`names_command_running_config`] on one path
/// spelling as written — no placement, no symlink landing. For a legacy
/// reading whose relative target has no known base (`detect/tee.rs`), the
/// same lexical judgement `protected::protected_path_lexical_block` makes
/// of such a spelling.
///
/// A FINAL-COMPONENT GLOB (`{W}/hooks/*.json`, `scripts/*.py`; backlog
/// 2e704124) names whatever it can expand to, so it counts as naming
/// command-running configuration when it COULD match a name the predicates
/// name in that directory (fail-closed): the hook-wiring name `hooks.json`
/// in a `hooks` directory, or a deny-target row's entry directly in it
/// ([`deny_targets::may_match_child_unlifted`]). `is_protected` already
/// judges a glob by its literal prefix (`protected::protected_glob_deny`). A
/// literal file whose name holds `*` (`'*.json'`, quoted) is a value this
/// predicate cannot tell from the glob, and is judged as the glob (the
/// restrictive side).
pub(crate) fn spelling_names_command_running_config(p: &str, ctx: &PathCtx) -> bool {
    use crate::detect::rm::new_layer;
    let l = p.to_lowercase();
    let hook_wiring = l == "hooks/hooks.json" || l.ends_with("/hooks/hooks.json");
    let glob_child = match l.rsplit_once('/') {
        Some((parent, last)) if last.contains(['*', '?', '[']) => {
            let dir = parent.rsplit('/').next().unwrap_or(parent);
            (dir == "hooks" && deny_targets::globs_may_intersect(last, "hooks.json"))
                || deny_targets::may_match_child_unlifted(
                    parent,
                    last,
                    ctx.scope.session_cwd(),
                    deny_targets::Rows::All,
                )
        }
        _ => false,
    };
    new_layer::is_protected(p)
        || deny_targets::matches_any_row_unlifted(p, ctx.scope.session_cwd())
        || hook_wiring
        || glob_child
}

/// `target` as an absolute path value with no `..` component, or why not.
fn place(target: &Value, cwd: &Value, ctx: &PathCtx) -> Result<String, String> {
    let abs = absolute_spelling(target, cwd, ctx)?;
    if abs.split('/').any(|c| c == "..") {
        return Err(format!(
            "`{abs}` has a `..` component, so where it lands is not decided by its spelling"
        ));
    }
    Ok(abs)
}

/// The absolute spelling of `target` at `cwd` (relative joined to the hook
/// cwd), `..` components kept; [`place`] without its `..` refusal.
fn absolute_spelling(target: &Value, cwd: &Value, ctx: &PathCtx) -> Result<String, String> {
    let p = match super::eval::resolve_at(cwd, target.clone()) {
        Value::Literal(p) => p,
        Value::Undetermined(why) => return Err(why),
    };
    if p.is_empty() {
        return Err("empty target".into());
    }
    let abs = if p.starts_with('/') {
        p
    } else {
        match ctx.hook_cwd {
            Some(h) if h.starts_with('/') => format!("{}/{p}", h.trim_end_matches('/')),
            _ => return Err(format!("relative path `{p}` with no known absolute cwd")),
        }
    };
    Ok(abs)
}

/// Table C class of the absolute, `..`-free value `path` (see [`classify`]).
fn class_of(effect: Effect, path: &str, scope: &SafeRoots) -> Result<PathClass, String> {
    use crate::detect::rm::new_layer;
    use crate::detect::{harm_mark, protected_call as protected};
    use crate::scope::Placement;
    use harness_core::verdict::Determination;

    let undet = |u: &dyn std::fmt::Display| format!("`{path}` cannot be placed: {u}");
    let legacy = crate::detect::Ctx::new(scope, "");

    // System.
    match new_layer::home_harm(path, scope) {
        Determination::Known(true) => return Ok(PathClass::System),
        Determination::Known(false) => {}
        Determination::Undetermined(u) => return Err(undet(&u)),
    }
    let system = new_layer::system_spellings(path, scope).iter().any(|p| {
        p.is_empty() || crate::scope::is_inside_system_dir(p) || harm_mark::is_raw_disk(p)
    });
    if system && legacy.confined_root("rm", &[path]).is_none() {
        return Ok(PathClass::System);
    }
    match protected::real_system_path_block("write", path, &legacy) {
        Ok(Some(d)) if d.is_system_harm() => return Ok(PathClass::System),
        Ok(_) => {}
        Err(u) => return Err(undet(&u)),
    }

    // Protected (lifted strictly inside a linked worktree checkout).
    let landing = match protected::physical_landing(path, None) {
        Some(Determination::Known(real)) => real,
        Some(Determination::Undetermined(u)) => return Err(undet(&u)),
        None => return Err(undet(&"its physical landing cannot be resolved")),
    };
    let spellings = [path, landing.as_str()];
    let lifted = checkout_root_of(path, scope).is_some();
    if !lifted && spellings.iter().any(|p| new_layer::is_protected(p)) {
        return Ok(PathClass::Protected);
    }

    // Workflow.
    if spellings
        .iter()
        .any(|p| crate::exclude::is_workflow_path(p))
    {
        return Ok(PathClass::Workflow);
    }

    // Persistence: a NEW file only, so only for an effect that may create it.
    let creates = matches!(
        effect,
        Effect::Truncate | Effect::Append | Effect::Link | Effect::CreateTree
    );
    if creates
        && spellings
            .iter()
            .any(|p| protected::launch_agents_new_file_ask("write", p).is_some())
    {
        return Ok(PathClass::Persistence);
    }

    // Scratch (strictly inside; a temp / cache root itself is not Scratch).
    match scope.classify_disposable_value(path) {
        Determination::Known(Placement::Inside { .. }) => return Ok(PathClass::Scratch),
        Determination::Known(_) => {}
        // No temp / cache root is known for the session (e.g. `TMPDIR`
        // unset): "is it Scratch" is undetermined, but a path strictly inside
        // the session's OWN linked checkout is OwnWorktree whatever the
        // answer — the two classes are the same Allow cell for every caller
        // (`known_allow`, `tee`), and own-worktree is decided on its own
        // evidence below. Anything else stays undetermined (5ab1661f).
        Determination::Undetermined(u) => {
            if new_layer::own_worktree(path, scope) {
                return Ok(PathClass::OwnWorktree);
            }
            return Err(undet(&u));
        }
    }

    // OwnWorktree / OtherWorktree: an Undetermined is "not that class".
    if new_layer::own_worktree(path, scope) {
        return Ok(PathClass::OwnWorktree);
    }
    if let Determination::Known(Placement::Inside { .. }) = scope.classify_worktree_value(path) {
        return Ok(PathClass::OtherWorktree);
    }

    // Project / Other.
    match scope.classify_value(path) {
        Determination::Known(Placement::Inside { .. } | Placement::IsRoot { .. }) => {
            Ok(PathClass::Project)
        }
        Determination::Known(Placement::Outside { .. }) => Ok(PathClass::Other),
        Determination::Undetermined(u) => Err(undet(&u)),
    }
}
