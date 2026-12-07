//! Fact vocabulary of the `pipeline_overlay` rule family (catalog C4,
//! mig-c4-pipeline-overlay).
//!
//! Facts only. Which overlay site is being decided and the reason of the verdict
//! it transforms are recorded here; `rules/pipeline_overlay.toml` decides what
//! each site does with them (an Ask for an unreadable payload, a refusal for an
//! internal error, an Ask turned into a refusal in a subagent or a `/flow`
//! driver session, a repeated refusal handed back as a question) and carries the
//! reason text. This module holds no verdict and builds no reason.

use crate::model::SYSTEM_HARM_MARK;

/// The overlay sites the rules name (`overlay.site`).
pub mod site {
    /// A non-empty hook payload that could not be parsed.
    pub const PAYLOAD_UNREADABLE: &str = "payload_unreadable";
    /// The analyser panicked, so the command was never analysed.
    pub const INTERNAL_ERROR: &str = "internal_error";
    /// An ask-class outcome reached inside a subagent.
    pub const SUBAGENT_ASK: &str = "subagent_ask";
    /// An ask-class outcome reached inside a subagent whose re-issue is mechanically
    /// derivable (backlog 116fcf48): still a refusal, but no human is needed.
    pub const SUBAGENT_REWRITABLE_DENY: &str = "subagent_rewritable_deny";
    /// An ask-class outcome reached in a registered `/flow` driver session.
    pub const FLOW_DRIVER_ASK: &str = "flow_driver_ask";
    /// Any Ask still standing at the last overlay (user ruling 2026-12-04, Ask
    /// eradication): it is printed as a Deny with the original reason kept.
    pub const FORMER_ASK: &str = "former_ask";
    /// Asked of a main-session former Ask BEFORE [`FORMER_ASK`] (user ruling
    /// 2026-12-08): only an `allow` verdict from the rules matters; any other
    /// outcome means "no", and the Ask continues to [`FORMER_ASK`].
    pub const FORMER_ASK_OFFER: &str = "former_ask_offer";
    /// A refusal the same session already received once for the same effect.
    pub const REPEAT_REFUSAL: &str = "repeat_refusal";
}

/// One observation of an overlay site.
#[derive(Debug, Clone, Default)]
pub struct PipelineOverlayFacts {
    /// The overlay site (exactly one of [`site`]).
    pub site: String,
    /// The reason of the verdict being transformed (empty when the site has none).
    pub reason: String,
    /// The transformed reason carries the system-harm mark
    /// ([`SYSTEM_HARM_MARK`]).
    pub system_harm: bool,
    /// Stable rule id of the reason being transformed (`rule_id::rule_id`);
    /// empty when the site has none.
    pub rule_id: String,
    /// `bang_run::suggestion` can build a byte-exact `! ...` line for the call.
    pub bang_offerable: bool,
    /// An interpreter / wrapper word appears in the command, so what would run
    /// is read out of a program text blastguard does not execute.
    pub interpreter_program: bool,
    /// Some word of the command (or the cwd) is, or may be, under `$HOME/.claude`
    /// (transcripts, memory, settings): ruling 2026-12-08, never offered. Restrictive
    /// when HOME is unknown.
    pub claude_home_target: bool,
}

impl PipelineOverlayFacts {
    /// A site with no inner reason.
    pub fn at(site: &str) -> Self {
        PipelineOverlayFacts {
            site: site.to_string(),
            ..Default::default()
        }
    }

    /// A site transforming a verdict whose reason is `reason`.
    pub fn over(site: &str, reason: &str) -> Self {
        PipelineOverlayFacts {
            site: site.to_string(),
            reason: reason.to_string(),
            system_harm: reason.contains(SYSTEM_HARM_MARK),
            ..Default::default()
        }
    }

    /// A former Ask of the main session, offered to the `former_ask_offer` rules.
    pub fn offer(
        reason: &str,
        rule_id: &str,
        bang_offerable: bool,
        interpreter_program: bool,
        claude_home_target: bool,
    ) -> Self {
        PipelineOverlayFacts {
            rule_id: rule_id.to_string(),
            bang_offerable,
            interpreter_program,
            claude_home_target,
            ..Self::over(site::FORMER_ASK_OFFER, reason)
        }
    }
}
