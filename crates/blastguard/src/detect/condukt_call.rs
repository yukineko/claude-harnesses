//! Backlog 12ba5845 (scout 2026-11-12 S1): the `condukt` call site.
//!
//! Granting autonomy is a human-only decision. Two command shapes switch
//! condukt's human gates off: `condukt state autonomy-set on` (writes the
//! shared autonomy switch) and a `HARNESS_AUTONOMOUS=…` / `CONDUKT_AUTONOMOUS=…`
//! assignment prefixed to a `condukt` invocation (the env beats the switch
//! file, `harness_core::autonomy`).
//!
//! This module only turns the segment's tokens into facts
//! ([`crate::facts::condukt`]) and asks the engine; every conclusion comes
//! from `rules/condukt.toml`. A record no rule covers, or one the engine
//! cannot decide, is refused (Ask), never allowed. Whether an Ask reaches a
//! human or becomes a Deny is decided in `main.rs` (`harden_for_subagent`).
//!
//! Matching is on the parsed command word and its argv tokens, never on raw
//! command text. It does NOT see an assignment made in an earlier statement
//! (`export CONDUKT_AUTONOMOUS=1; condukt …`): that is a separate segment.

use super::words::{first_shell_word, is_assignment, is_bare_redirect_op, is_redirect_token};
use super::{has_unresolvable_expansion, Decision};
use crate::facts::condukt::{class, CondukFacts};

/// Env variables whose value overrides the autonomy switch
/// (`harness_core::autonomy`: `HARNESS_AUTONOMOUS`, then the legacy
/// `CONDUKT_AUTONOMOUS`).
const AUTONOMY_ENV: [&str; 2] = ["HARNESS_AUTONOMOUS", "CONDUKT_AUTONOMOUS"];

/// Judge a `condukt` invocation. `prefix` is every token of the segment before
/// the `condukt` command word; `rest` is the argv after it.
pub(super) fn analyze_condukt(prefix: &[&str], rest: &[&str]) -> Decision {
    judge(&condukt_facts(prefix, rest))
}

/// Evaluate `facts` with the bundled condukt rules and record the outcome for
/// shadow composition.
fn judge(facts: &CondukFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Condukt);
    let (outcome, rule_id) = rules.evaluate_condukt(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "a condukt call was not covered by any declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

fn facts_of(class: &str, detail: impl Into<String>) -> CondukFacts {
    CondukFacts {
        classes: vec![class.to_string()],
        detail: detail.into(),
    }
}

fn condukt_facts(prefix: &[&str], rest: &[&str]) -> CondukFacts {
    if let Some(tok) = autonomy_env_grant(prefix) {
        return facts_of(class::ENV_GRANT, tok);
    }
    let none = || facts_of(class::NONE, "");
    let args = positional_args(rest);
    let Some(group_tok) = args.first() else {
        return none();
    };
    let Some(group) = literal(group_tok) else {
        return facts_of(class::SUBCOMMAND_UNRESOLVED, *group_tok);
    };
    if group != "state" {
        return none();
    }
    let Some(action_tok) = args.get(1) else {
        return none();
    };
    let Some(action) = literal(action_tok) else {
        return facts_of(class::ACTION_UNRESOLVED, *action_tok);
    };
    if action != "autonomy-set" {
        return none();
    }
    let modes = &args[2..];
    match modes {
        [only] if literal(only).as_deref() == Some("off") => none(),
        [] if rest.iter().any(|t| *t == "--help" || *t == "-h") => none(),
        _ => facts_of(class::AUTONOMY_SET, modes.join(" ")),
    }
}

/// The first `prefix` token assigning an autonomy env variable a value that is
/// not a literal false spelling (or empty).
fn autonomy_env_grant<'a>(prefix: &[&'a str]) -> Option<&'a str> {
    for tok in prefix {
        // `env` reads `"CONDUKT_AUTONOMOUS=1"` as an assignment after the
        // shell removes the quotes, so judge the unquoted word.
        let word = first_shell_word(tok).unwrap_or_else(|| (*tok).to_string());
        if !is_assignment(&word) {
            continue;
        }
        let Some((name, value)) = word.split_once('=') else {
            continue;
        };
        if !AUTONOMY_ENV.contains(&name) {
            continue;
        }
        let lowered = value.trim().to_ascii_lowercase();
        let literal_false = !has_unresolvable_expansion(tok)
            && matches!(lowered.as_str(), "" | "0" | "false" | "no" | "off");
        if !literal_false {
            return Some(tok);
        }
    }
    None
}

/// The argv tokens that are neither flags nor shell redirections (a bare
/// redirect operator also owns the token after it).
fn positional_args<'a>(rest: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let t = rest[i];
        if t.is_empty() {
            i += 1;
        } else if is_bare_redirect_op(t) {
            i += 2;
        } else if is_redirect_token(t) || t.starts_with('-') {
            i += 1;
        } else {
            out.push(t);
            i += 1;
        }
    }
    out
}

/// The unquoted literal text of `tok`, or `None` when it holds an expansion
/// or glob blastguard cannot resolve.
fn literal(tok: &str) -> Option<String> {
    if has_unresolvable_expansion(tok) || tok.contains(['(', ')', '*', '?', '[', '{']) {
        return None;
    }
    first_shell_word(tok)
}
