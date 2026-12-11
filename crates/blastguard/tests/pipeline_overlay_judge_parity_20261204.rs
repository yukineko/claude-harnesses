#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! mig-c4-pipeline-overlay: the declarative overlay rules answer exactly what the
//! hand-written builders of `src/main.rs` answered (text byte-identical, system
//! harm stays Deny, an unknown site is a Deny).

use blastguard::facts::pipeline_overlay::{site, PipelineOverlayFacts};
use blastguard::model::{Decision, SYSTEM_HARM_MARK};
use blastguard::rule_id::{rule_id, INTERNAL_ERROR_REASON};
use blastguard::ruleengine::judge_pipeline_overlay;

#[test]
fn internal_error_is_the_classified_reason() {
    let d = judge_pipeline_overlay(&PipelineOverlayFacts::at(site::INTERNAL_ERROR));
    assert_eq!(d, Decision::Deny(INTERNAL_ERROR_REASON.to_string()));
    assert_eq!(rule_id(INTERNAL_ERROR_REASON), "internal-error");
}

#[test]
fn unreadable_payload_is_an_ask() {
    let d = judge_pipeline_overlay(&PipelineOverlayFacts::at(site::PAYLOAD_UNREADABLE));
    let Decision::Ask(r) = d else {
        panic!("not an Ask: {d:?}")
    };
    assert!(r.starts_with("blastguard could not parse this hook payload, so the tool call was never analysed — refusing to guess."));
}

#[test]
fn subagent_and_flow_driver_keep_the_inner_reason_verbatim() {
    for s in [site::SUBAGENT_ASK, site::FLOW_DRIVER_ASK] {
        let d = judge_pipeline_overlay(&PipelineOverlayFacts::over(s, "INNER {overlay.reason} X"));
        let Decision::Deny(r) = d else {
            panic!("{s}: not a Deny")
        };
        assert!(r.ends_with("\n\nINNER {overlay.reason} X"), "{s}: {r}");
    }
}

#[test]
fn repeat_refusal_becomes_a_question_but_system_harm_stays_deny() {
    let d = judge_pipeline_overlay(&PipelineOverlayFacts::over(site::REPEAT_REFUSAL, "no"));
    assert_eq!(
        d,
        Decision::Deny("no\n\n(2度目の同一要求です。Ask は根絶済み (ruling 2026-12-04) のため Deny のままです。別の方法で進めてください。)".to_string())
    );
    let harm = format!("no {SYSTEM_HARM_MARK}");
    let d = judge_pipeline_overlay(&PipelineOverlayFacts::over(site::REPEAT_REFUSAL, &harm));
    assert_eq!(d, Decision::Deny(harm));
}

#[test]
fn unknown_site_is_a_deny() {
    let d = judge_pipeline_overlay(&PipelineOverlayFacts::over("no_such_site", "x"));
    assert!(d.is_deny(), "{d:?}");
}
