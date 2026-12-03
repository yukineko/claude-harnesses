//! Call site of the `egress` rule family (catalog C5 Egress): a fetch / decode
//! stage piped into an interpreter, the body a here-string or process
//! substitution hands an interpreter, `curl` / `wget` uploading a file reference,
//! `nc` fed a file on stdin, and bash's `/dev/tcp/` / `/dev/udp/` pseudo-devices.
//!
//! Since mig-c5-egress (2026-12-03) this module holds NO verdict. The pipeline /
//! body / argument scans in `sinks.rs` and `detect.rs` observe which egress shape
//! a stage, a body, an argument list or a line holds and hand it here as an
//! [`EgressFacts`]; `rules/egress.toml` decides. A record no rule covers, or one
//! the engine cannot decide, is refused (Deny): a shape observed but not
//! understood is never allowed.
//!
//! Split by responsibility: recognising the shape (wrapper-aware command words,
//! option-word normalisation, upload flag operands) is analysis and stays in
//! `sinks.rs`; what the shape MEANS (Deny / Ask, and the wording) is judgement
//! and lives in the toml.

use super::Decision;
use crate::facts::egress::{class, EgressFacts};

fn facts_of(class: &str, up: &str, down: &str, target: &str) -> EgressFacts {
    EgressFacts {
        classes: vec![class.to_string()],
        up: up.to_string(),
        down: down.to_string(),
        target: target.to_string(),
    }
}

/// Let `rules/egress.toml` decide what the observed shape means and record the
/// outcome for shadow composition. A record no rule covers is refused (Deny).
fn judge(facts: &EgressFacts) -> Decision {
    let rules = crate::ruleengine::RuleSet::bundled_for(crate::ruleengine::Family::Egress);
    let (outcome, rule_id) = rules.evaluate_egress(facts);
    let decision = match outcome {
        crate::ruleengine::Outcome::Covered(d) => d,
        crate::ruleengine::Outcome::NotCovered => Decision::deny(
            "an egress check matched no declarative rule; blastguard refuses to guess",
        ),
        crate::ruleengine::Outcome::Undetermined(why) => Decision::deny(why),
    };
    super::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    decision
}

/// What one adjacent pipe-stage pair was observed to be. Priority is
/// fetch-into-interpreter, then fetch-into-unresolved, then
/// unresolved-into-interpreter. `None` when the pair is none of them.
pub(super) fn pipe_pair(
    up_is_fetch: bool,
    down_is_interp: bool,
    up_unresolvable: bool,
    down_unresolvable: bool,
    up_display: &str,
    down_display: &str,
) -> Option<Decision> {
    let which = if up_is_fetch && down_is_interp {
        class::FETCH_TO_INTERPRETER
    } else if up_is_fetch && down_unresolvable {
        class::FETCH_TO_UNRESOLVED
    } else if down_is_interp && up_unresolvable {
        class::UNRESOLVED_TO_INTERPRETER
    } else {
        return None;
    };
    Some(judge(&facts_of(which, up_display, down_display, "")))
}

/// The body an interpreter reads as its own script fetches or decodes.
pub(super) fn body_fetch() -> Decision {
    judge(&facts_of(class::BODY_FETCH, "", "", ""))
}

/// `curl` / `wget` (`cmd`) uploading the file reference `op` to a URL.
pub(super) fn upload(cmd: &str, op: &str) -> Decision {
    judge(&facts_of(class::UPLOAD, cmd, "", op))
}

/// `nc` reading `target` on stdin.
pub(super) fn nc_stdin(target: &str) -> Decision {
    judge(&facts_of(class::NC_STDIN, "", "", target))
}

/// The `/dev/tcp/` / `/dev/udp/` pseudo-device, read off the whole line.
pub(super) fn dev_tcp() -> Decision {
    judge(&facts_of(class::DEV_TCP, "", "", ""))
}
