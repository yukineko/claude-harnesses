//! git-migrate (2026-12-01): the call-site glue between `detect` and the
//! declarative git rules (`rules/git.toml`).
//!
//! Nothing here decides. This file turns one `git` invocation (`rest` = its
//! arguments, after wrapper and shell-string unwrapping) into facts
//! ([`crate::facts::git::GitFacts`]) and maps the engine's outcome onto a
//! [`Decision`]:
//! - argv-only facts (`git.sub`, `git.push`, `git.refspec`) are read by
//!   [`git_argv_facts`];
//! - what the state / path / worktree classifiers observed (`git.probe` =
//!   `seen`, `git.seen` = one class word per observation, plus `git.op` /
//!   `git.dir` / `git.what` / `git.why`) comes from `git::git_state_probe`, which
//!   stays fact-producing code: the fixed-id rules in `rules/git.toml` pick the
//!   weight and own the wording;
//! - an engine outcome that is not a rule decision resolves to Ask (cannot
//!   determine -> restrictive side).

use super::git::{git_state_probe, git_subcommand_index, Probe};
use super::{first_shell_word, has_short, normalized_command, Ctx, Decision, VerdictAcc};
use crate::facts::git::{probe, push_class, GitFacts, Seen};
use crate::ruleengine::{Outcome, RuleSet};
use harness_core::verdict::Determination;

/// The argv-only facts of one `git` invocation (`probe` is `unprobed`).
///
/// `git.push` is filled only when the subcommand is `push`:
/// `force` for `--force` / `-f` (also bundled short flags) / `--force-with-lease`
/// (bare or `=<ref>`); `delete` for `--delete` / `-d` / an empty-source refspec
/// (`:branch`); `plus_refspec` for a refspec whose source side begins with `+`
/// (the first such refspec is `git.refspec`).
pub(crate) fn git_argv_facts(rest: &[&str]) -> GitFacts {
    let mut facts = GitFacts {
        sub: None,
        push: Vec::new(),
        refspec: None,
        probe: probe::UNPROBED.to_string(),
        seen: Vec::new(),
        op: String::new(),
        dir: String::new(),
        what: String::new(),
        why: String::new(),
        adj: Vec::new(),
        adj_reason: String::new(),
    };
    let Some(idx) = git_subcommand_index(rest) else {
        return facts;
    };
    let sub = normalized_command(rest[idx]);
    if sub == "push" {
        let tail = &rest[idx + 1..];
        if tail.iter().any(|t| {
            *t == "--force" || *t == "--force-with-lease" || t.starts_with("--force-with-lease=")
        }) || has_short(tail, 'f')
        {
            facts.push.push(push_class::FORCE.to_string());
        }
        if tail.contains(&"--delete")
            || has_short(tail, 'd')
            || tail
                .iter()
                .any(|t| !t.starts_with('-') && t.starts_with(':'))
        {
            facts.push.push(push_class::DELETE.to_string());
        }
        if let Some(refspec) = tail.iter().find(|t| refspec_source_is_force(t)) {
            facts.push.push(push_class::PLUS_REFSPEC.to_string());
            facts.refspec = Some((*refspec).to_string());
        }
    }
    facts.sub = Some(sub);
    facts
}

/// The `git push` refusal the argv-only rules give `rest`, if any (the
/// force-push / remote-deletion / `+refspec` tier). `None` when `rest` is not a
/// refused push.
pub(super) fn git_push_refusal(rest: &[&str]) -> Option<Decision> {
    let facts = git_argv_facts(rest);
    if facts.push.is_empty() {
        return None;
    }
    let (outcome, _) =
        RuleSet::bundled_git().evaluate_git_with_rule_id(&Determination::Known(Some(facts)));
    match outcome {
        Outcome::Covered(Decision::Allow) => None,
        Outcome::Covered(d) => Some(d),
        Outcome::Undetermined(why) => Some(Decision::ask(why)),
        Outcome::NotCovered => Some(Decision::ask(
            "git: no declarative rule covers this push; confirm with the user",
        )),
    }
}

/// Whether the filesystem holding the process cwd folds ASCII case: the cwd's last component
/// with its case flipped resolves to the same inode. `false` when it cannot be observed (a
/// cwd without a letter in its last component, an unreadable cwd, a non-unix target): an
/// unobservable filesystem is not treated as case-insensitive (policy: undeterminable is Allow).
fn cwd_fs_is_case_insensitive() -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let Ok(cwd) = std::env::current_dir() else {
            return false;
        };
        let Some(name) = cwd.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let flipped: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_lowercase() {
                    c.to_ascii_uppercase()
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        if flipped == name {
            return false;
        }
        match (
            std::fs::metadata(&cwd),
            std::fs::metadata(cwd.with_file_name(&flipped)),
        ) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// True when `w` (as the shell hands it to git) names the main branch.
fn names_main(w: &str) -> bool {
    match first_shell_word(w) {
        Some(v) => {
            v == "main"
                || v == "refs/heads/main"
                // On a case-insensitive filesystem (macOS APFS default) `Main` IS the `main`
                // ref file: `git branch -D Main` there deletes main (observed, tests/
                // audit_b_memory_rules_20261107.rs t1b_f4b). Only when the cwd's filesystem
                // is observed to be case-insensitive; a case-sensitive one names another branch.
                || ((v.eq_ignore_ascii_case("main") || v.eq_ignore_ascii_case("refs/heads/main"))
                    && cwd_fs_is_case_insensitive())
        }
        // cannot unquote: fail closed when `main` appears in the word
        None => w.contains("main"),
    }
}

/// Ruling 2026-12-08 (docs/specs/blastguard-policy.md section 1, system harm =
/// the main branch): `git branch -d/-D/--delete main`, `git branch -m/-M/--move
/// main ...` (or `-M <x> main`, overwriting main), `git branch -f main ...`
/// and `git update-ref -d refs/heads/main` are Deny. Other branches are not
/// judged here.
pub(super) fn main_ref_refusal(rest: &[&str]) -> Option<Decision> {
    let idx = git_subcommand_index(rest)?;
    let sub = first_shell_word(rest[idx]).unwrap_or_else(|| rest[idx].to_string());
    let args = &rest[idx + 1..];
    let deny = || {
        Some(Decision::deny(
            "git: this deletes, renames or moves the main branch ref — git is only guarded for main (merge / push), so destroying main itself is refused",
        ))
    };
    match sub.as_str() {
        "branch" => {
            let flags: Vec<String> = args
                .iter()
                .filter(|t| t.starts_with('-'))
                .filter_map(|t| first_shell_word(t))
                .collect();
            let has = |short: char, long: &str| {
                flags.iter().any(|f| {
                    (f.starts_with("--") && f.len() > 2 && long.starts_with(f.as_str()))
                        || (!f.starts_with("--") && f.starts_with('-') && f[1..].contains(short))
                })
            };
            let operands: Vec<&&str> = args.iter().filter(|t| !t.starts_with('-')).collect();
            let any_main = operands.iter().any(|t| names_main(t));
            let first_main = operands.first().is_some_and(|t| names_main(t));
            let delete = has('d', "--delete") || has('D', "--delete");
            let mv = has('m', "--move") || has('M', "--move");
            let force = has('f', "--force") || has('D', "--force") || has('M', "--force");
            if (delete && any_main) || (mv && (first_main || (force && any_main))) {
                return deny();
            }
            // `git branch -f main <start>` moves main
            if !delete && !mv && has('f', "--force") && first_main {
                return deny();
            }
            None
        }
        "update-ref" => {
            let del = args.iter().any(|t| {
                first_shell_word(t).is_some_and(|f| {
                    f == "-d" || (f.starts_with("--d") && "--delete".starts_with(f.as_str()))
                })
            });
            let any_main = args.iter().any(|t| !t.starts_with('-') && names_main(t));
            if del && any_main {
                return deny();
            }
            None
        }
        _ => None,
    }
}

/// Judge one `git` invocation: classifier facts + argv facts -> `rules/git.toml`.
pub(super) fn git_verdict(
    rest: &[&str],
    seg: Option<&str>,
    env: &[&str],
    ctx: &Ctx<'_>,
) -> Decision {
    // ruling 2026-12-08: git guards main only; destroying or moving the main
    // ref is Deny for every payload kind, before any other classifier runs.
    if let Some(d) = main_ref_refusal(rest) {
        return d;
    }
    let facts = git_argv_facts(rest);
    let first = judge_probe(facts.clone(), git_state_probe(rest, seg, env, ctx, false));
    // The most severe of the write-target judgment and the per-subcommand arms
    // (Deny > Ask > Allow): an Ask from the write targets returns before the
    // arms run, so when the first pass is an Ask the arms run again with that
    // Ask ignored, and a Deny they give (for example `git checkout -- <protected
    // tree>`) is not hidden by it.
    if !first.is_ask() {
        return first;
    }
    let arms = judge_probe(facts, git_state_probe(rest, seg, env, ctx, true));
    if arms.is_deny() {
        arms
    } else {
        first
    }
}

/// Judge one probe outcome against the rules.
fn judge_probe(mut facts: GitFacts, probe: Probe) -> Decision {
    match probe {
        Probe::Allow => {
            facts.probe = probe::ALLOW.to_string();
            evaluate(facts)
        }
        // Another family's outcome, already judged by that family's own rules.
        Probe::Foreign(d) => d,
        // Observations judged in order: the first refusing one wins, else the
        // first undetermined one (`VerdictAcc`).
        Probe::Seen(observed) => {
            let mut acc = VerdictAcc::default();
            for s in &observed {
                if let Some(deny) = acc.record(evaluate_seen(facts.clone(), s)) {
                    return deny;
                }
            }
            acc.finish()
        }
    }
}

/// The decision for one git-adjacent observation (`class` is a
/// [`crate::facts::git::adj_class`] word, `reason` the observer's wording,
/// empty when the rule's own text applies). The words come from
/// `facts::git_stage` / `facts::git_unmerged` / the apply-patch reader;
/// `rules/git.toml` maps them to the verdict. An outcome that is not a rule
/// decision resolves to Ask. The outcome (with its rule id) is also recorded
/// for the shadow composition (the collector tee shares).
pub(super) fn adj_decision(class: &str, reason: impl Into<String>) -> Decision {
    let mut facts = git_argv_facts(&[]);
    facts.adj.push(class.to_string());
    facts.adj_reason = reason.into();
    let (outcome, rule_id) =
        RuleSet::bundled_git().evaluate_git_with_rule_id(&Determination::Known(Some(facts)));
    let decision = match outcome {
        Outcome::Covered(d) => d,
        Outcome::Undetermined(why) => Decision::ask(why),
        Outcome::NotCovered => {
            Decision::ask("git: no declarative rule covers this command; confirm with the user")
        }
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// `git branch` (`worktree` false) / `git worktree` (true) force-removal: the
/// `facts::git_unmerged` observation judged by the rules.
pub(super) fn unmerged_outcome(
    ctx: &Ctx<'_>,
    worktree: bool,
    globals: &[&str],
    args: &[&str],
) -> Decision {
    use crate::facts::git_unmerged::{branch_class, worktree_class, GitBase};
    let loc = GitBase {
        base: ctx.base_for("git"),
        scope: ctx.scope,
    };
    adj_outcome(if worktree {
        worktree_class(&loc, globals, args)
    } else {
        branch_class(&loc, globals, args)
    })
}

/// `git add` / `git stage` (`add` true) or `git commit`: the
/// `facts::git_stage` observation judged by the rules.
pub(super) fn stage_outcome(add: bool, args: &[&str], seg: Option<&str>) -> Decision {
    use crate::facts::git_stage::{add_class, commit_class};
    adj_outcome(if add {
        add_class(args, seg)
    } else {
        commit_class(args, seg)
    })
}

/// The decision for what a git-adjacent fact producer reported: nothing
/// reported is `Allow`; a reported word is judged by the rules
/// ([`adj_decision`]).
pub(super) fn adj_outcome(adj: Option<crate::facts::git::Adj>) -> Decision {
    match adj {
        None => Decision::Allow,
        Some(a) => adj_decision(a.class, a.reason),
    }
}

/// The decision for one observation of a git state / path classifier: `base`
/// (the argv facts) plus the [`Seen`] class word and its dynamic parts, judged by
/// `rules/git.toml`. A class no rule covers is a refusal (Deny), never an Allow
/// and never silence; an outcome that is not a rule decision resolves to Ask.
fn evaluate_seen(base: GitFacts, s: &Seen) -> Decision {
    let mut facts = base;
    facts.probe = probe::SEEN.to_string();
    facts.seen = vec![s.class.to_string()];
    facts.op = s.op.clone();
    facts.dir = s.dir.clone();
    facts.what = s.what.clone();
    facts.why = s.why.clone();
    let (outcome, rule_id) =
        RuleSet::bundled_git().evaluate_git_with_rule_id(&Determination::Known(Some(facts)));
    match outcome {
        // A rule matched (`rule_id`), or the rules failed to load (all denied).
        Outcome::Covered(d) if rule_id.is_some() || matches!(d, Decision::Deny(_)) => d,
        // Covered without a rule: the observation matched none of them.
        Outcome::Covered(_) => Decision::deny(format!(
            "blastguard has no rule for the git observation `{}`; refusing",
            s.class
        )),
        Outcome::Undetermined(why) => Decision::ask(why),
        Outcome::NotCovered => {
            Decision::ask("git: no declarative rule covers this command; confirm with the user")
        }
    }
}

/// The wording the rules give `s` (for a caller that embeds a git refusal in its
/// own reason, e.g. an environment variable that makes git run a command).
pub(super) fn seen_reason(s: Seen) -> String {
    match evaluate_seen(git_argv_facts(&[]), &s) {
        Decision::Deny(r) | Decision::Ask(r) => r,
        Decision::Allow => "blastguard refuses this git shape".to_string(),
    }
}

fn evaluate(facts: GitFacts) -> Decision {
    match RuleSet::bundled_git()
        .evaluate_git_with_rule_id(&Determination::Known(Some(facts)))
        .0
    {
        Outcome::Covered(d) => d,
        Outcome::Undetermined(why) => Decision::ask(why),
        Outcome::NotCovered => {
            Decision::ask("git: no declarative rule covers this command; confirm with the user")
        }
    }
}

/// True if `tok` is a non-flag `git push` argument whose refspec SOURCE side (the part
/// before the first `:`, or the whole token if there is no `:`) begins with a literal
/// `+`. That `+` is git's own force-refspec syntax (`git push origin +main`,
/// `git push origin +src:dst`): it forces the update of that one ref exactly as `--force`
/// does for the whole invocation, just spelled on the refspec.
///
/// Deliberately does NOT match: any `-`-prefixed token (flags, including `-u` /
/// `--set-upstream` and an operand passed to a value-taking flag); a plain remote /
/// branch / tag name (`main`, `v1.0`, `origin`); or a colon refspec whose source side
/// does NOT start with `+` (`HEAD:main`, `src:dst`).
fn refspec_source_is_force(tok: &str) -> bool {
    if tok.starts_with('-') {
        return false;
    }
    // Judge the value the shell hands to git: `"+x"`, `'+x'` and `\+x` all
    // arrive as `+x` (backlog 005d3a94). A word whose unquoting cannot be
    // determined is read raw AND is treated as forcing when it merely
    // contains a `+` at a possible word start (fail closed).
    let value = match first_shell_word(tok) {
        Some(v) => v,
        None => return tok.contains('+'),
    };
    if value.starts_with('-') {
        return false;
    }
    let source = value.split(':').next().unwrap_or(&value);
    source.starts_with('+')
}

/// `git filter-branch`: every filter option is a shell command git runs per commit, so it is an
/// exec shape whose embedded command is judged like any other.
pub(super) fn filter_branch_ban(sub: &str, args: &[String]) -> Option<super::git::GitExecBan> {
    use super::git::{exec_ban, long_opt, long_value};
    (0..args.len()).find_map(|i| {
        if args[i] == "--" {
            return None;
        }
        [
            ("--tree-filter", 6),
            ("--index-filter", 7),
            ("--msg-filter", 5),
            ("--env-filter", 5),
            ("--commit-filter", 8),
            ("--parent-filter", 8),
            ("--tag-name-filter", 10),
            ("--setup", 7),
        ]
        .iter()
        .find(|(full, min)| long_opt(&args[i], full, *min))
        .and_then(|(full, _)| exec_ban(&format!("{sub} {full}"), long_value(args, i)))
    })
}

/// What an alias that expanded to `refs` is refused for, beyond the state probe: the same main-ref
/// and push refusals the unaliased command gets.
pub(super) fn alias_refusal(refs: &[&str]) -> Option<Decision> {
    main_ref_refusal(refs).or_else(|| git_push_refusal(refs))
}

/// A `!` alias runs a shell line: that line is judged like any other command, and a Deny of it is
/// the verdict; otherwise the alias is the shell-alias observation.
pub(super) fn alias_shell_probe(value: &str, rest: &[&str], idx: usize, ctx: &Ctx<'_>) -> Probe {
    let op = normalized_command(rest[idx]);
    let op = op.as_str();
    let tail = &rest[idx + 1..];
    // git runs `sh -c '<value> "$@"'`: the words after the alias name are appended to the line.
    let mut line = value.trim().trim_start_matches('!').to_string();
    for t in tail {
        line.push(' ');
        line.push_str(t);
    }
    // A Deny or an Ask of the line it runs (`!git push --force origin main`) is the verdict;
    // an Ask is not dropped here (a stored shell alias was Allow when the push was the Ask).
    match super::analyze_shell_payload(&line, 1, ctx) {
        d @ (Decision::Deny(_) | Decision::Ask(_)) => return Probe::Foreign(d),
        Decision::Allow => {}
    }
    Probe::seen(
        Seen::new(crate::facts::git::seen_class::ALIAS_SHELL)
            .op(op)
            .what(value.trim()),
    )
}
