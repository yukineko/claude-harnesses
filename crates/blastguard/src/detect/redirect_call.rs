//! Call site of the `redirect` rule family (catalog C8, mig-c8-redirect).
//!
//! Holds NO verdict of its own. The redirect scan in `detect.rs` observes one
//! finding about one redirect target (it lands in a system directory, it is a
//! protected path, a relative target after an unresolvable `cd`, ...) and hands
//! it here as a [`RedirectFacts`] record; `rules/redirect.toml` decides what the
//! finding means. The wording of each finding is composed here (it names the
//! operator and the target) and inserted by the rule as `{redirect.detail}`.
//! A record no rule covers, or one the engine cannot decide, is refused (Ask).

use super::protected_call::Observed;
use super::Decision;
use crate::facts::protected::class as pclass;
use crate::facts::redirect::{class, op, RedirectFacts};

/// Evaluate one observation with the bundled redirect rules and record the
/// outcome for shadow composition.
pub(super) fn judge(op: &str, class: &str, detail: String) -> Decision {
    let facts = RedirectFacts {
        op: op.to_string(),
        classes: vec![class.to_string()],
        detail,
    };
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Redirect);
    let (outcome, rule_id) = rules.evaluate_redirect(&facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::ask(
            "a redirect check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::ask(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// The operator word of a redirect scan (`>` truncates, `>>` appends).
pub(super) fn op_of(append: bool) -> &'static str {
    if append {
        op::APPEND
    } else {
        op::TRUNCATE
    }
}

/// Judge what the protected / system-path classifiers observed on a redirect
/// target. The classifier's word is translated into the redirect vocabulary
/// (a system-directory landing is `system`; a protected path, workflow file,
/// unresolvable link or LaunchAgents new file is `protected`); a word this
/// translation does not know is read as `system` (the restrictive class).
pub(super) fn judge_observed(op: &str, obs: Observed) -> Decision {
    let word = match obs.class {
        pclass::WORKFLOW_FILE
        | pclass::PROTECTED_PATH
        | pclass::PROTECTED_UNRESOLVED
        | pclass::LAUNCH_AGENTS => class::PROTECTED,
        // The session transcript tree is refused outright (Deny), like a system landing.
        pclass::TRANSCRIPT_TREE => class::SYSTEM,
        _ => class::SYSTEM,
    };
    judge(op, word, obs.detail)
}

/// A relative redirect target `target` (operator `op_text` as typed) that
/// follows a `cd` / `pushd` / `popd` blastguard could not resolve.
pub(super) fn unplaceable(op_text: &str, target: &str) -> Decision {
    let kind = if op_text == ">>" {
        op::APPEND
    } else {
        op::TRUNCATE
    };
    judge(
        kind,
        class::UNPLACEABLE,
        format!(
            "'{op_text} {target}' is a RELATIVE redirect after an earlier cd/pushd/popd whose \
target directory blastguard could not statically resolve — it cannot tell whether this lands \
in a system directory or on a protected gate/config path, and refuses to guess"
        ),
    )
}

/// A truncating glob target `word` that cannot be placed.
pub(super) fn glob_unplaced(what: &str, word: &str) -> Decision {
    judge(
        op::TRUNCATE,
        class::GLOB_UNPLACED,
        format!(
            "{what} target `{word}` is a glob the shell expands to the files it matches, and \
blastguard cannot place it (only a final-component glob under a literal directory is placed, \
by that directory), so it cannot tell which files {what} would truncate and refuses to guess"
        ),
    )
}

/// A write (`verb`: `appends to` / `overwrites`) whose target names
/// command-running configuration.
pub(super) fn command_config(what: &str, verb: &str, target: &str) -> Decision {
    let kind = if verb == "appends to" {
        op::APPEND
    } else {
        op::TRUNCATE
    };
    judge(
        kind,
        class::COMMAND_CONFIG,
        format!(
            "{what} {verb} {target}, which names command-running configuration (a hook wiring \
file, a plugin hook, a gate script) or cannot be placed and so may name it — one written line \
adds a hook entry or a gate command, so blastguard cannot tell from the tool call whether this \
strengthens or disarms it, and refuses to guess (user ruling 2026-11-20)"
        ),
    )
}

/// A heredoc body written to a file that an undetermined word of another
/// command may name.
pub(super) fn heredoc_undetermined() -> Decision {
    judge(
        op::HEREDOC,
        class::HEREDOC_UNDETERMINED,
        "a here-document body is written to a file that an undetermined word of another command may name — blastguard cannot tell whether that command uses it".to_string(),
    )
}

/// The finding text for a truncating redirect onto a file whose current
/// contents would be lost (`observed`: what the recoverability probe found).
pub(super) fn existing_detail(target: &str, observed: &str) -> String {
    format!("'> {target}' destroys the file's current contents and {observed}")
}
