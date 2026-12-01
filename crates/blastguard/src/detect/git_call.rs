//! git-migrate (2026-12-01): the call-site glue between `detect` and the
//! declarative git rules (`rules/git.toml`).
//!
//! Nothing here decides. This file turns one `git` invocation (`rest` = its
//! arguments, after wrapper and shell-string unwrapping) into facts
//! ([`crate::facts::git::GitFacts`]) and maps the engine's outcome onto a
//! [`Decision`]:
//! - argv-only facts (`git.sub`, `git.push`, `git.refspec`) are read by
//!   [`git_argv_facts`];
//! - the severity word the state / path / worktree classifiers reached
//!   (`git.probe`, with their reason verbatim as `git.probe_reason`) comes from
//!   `git::git_state_probe`, which stays fact-producing code;
//! - an engine outcome that is not a rule decision resolves to Ask (cannot
//!   determine -> restrictive side).

use super::git::{git_state_probe, git_subcommand_index};
use super::{first_shell_word, has_short, normalized_command, Ctx, Decision};
use crate::facts::git::{probe, push_class, GitFacts};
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
        probe_reason: String::new(),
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

/// Judge one `git` invocation: classifier facts + argv facts -> `rules/git.toml`.
pub(super) fn git_verdict(
    rest: &[&str],
    seg: Option<&str>,
    env: &[&str],
    ctx: &Ctx<'_>,
) -> Decision {
    let mut facts = git_argv_facts(rest);
    let (word, reason) = match git_state_probe(rest, seg, env, ctx) {
        Decision::Allow => (probe::ALLOW, String::new()),
        Decision::Ask(r) => (probe::ASK, r),
        Decision::Deny(r) => (probe::DENY, r),
    };
    facts.probe = word.to_string();
    facts.probe_reason = reason;
    evaluate(facts)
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
