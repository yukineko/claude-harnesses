// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 3 (docs/DESIGN-fde-stage4-sources.md): `fde intake` records the
//! claimed backlog task's `tags` in `intake.json`.
//!
//! OBSERVATION (2026-12-14, on fde-s4-red, real `backlog` built from this tree):
//! `backlog next --claim` prints the claimed task as pretty JSON that DOES include
//! a `"tags": [...]` array (ran `backlog add --tag scout --tag hyp:h1 ...` then
//! `backlog next --claim`; stdout carried `"tags": ["scout","hyp:h1"]`). So no
//! backlog-side change nor `backlog list --json` fallback is needed.
//!
//! INTERFACE ASSUMPTIONS (the implementer may pick the exact encoding of the
//! undetermined marker, but not weaken these):
//! * `intake.json` (in the target's fde state dir) gets a top-level `tags` JSON
//!   array of strings when the claim output has a well-formed `tags` array.
//! * When `tags` is missing / not an array / has non-string elements, `tags` MUST
//!   NOT be written as `[]` (an empty set reads as "no supply source"), and the
//!   file must say `undetermined` somewhere. (Whether intake then exits 0 or
//!   refuses is not fixed here: a refusal that writes no `intake.json` also
//!   satisfies "not recorded as empty".)
//!
//! NOT proven here (design "そのテストが証明しないこと"): that backlog's tags are
//! attached correctly by whoever filed the task.

mod common;
mod stage3_p8_support;

use std::fs;

use common::{code, show, snapshot_files, Engagement};
use stage3_p8_support::{run, Stub, HASHKEY, TASK};

fn intake_with_claim_json(claim_json: &str) -> (Engagement, Stub, std::process::Output) {
    let e = Engagement::new(&[("R1", "first")]);
    let s = Stub::new();
    s.next_returns(TASK);
    // Override the stdout `next_returns` scripted, keeping the claim record.
    fs::write(s.dir.join("next.out"), claim_json).unwrap();
    let out = run(
        &s,
        true,
        e.root(),
        &e.state.path,
        &["intake", "--task", TASK, "--spec", e.spec_str()],
    );
    (e, s, out)
}

fn find_intake_json(e: &Engagement) -> Option<serde_json::Value> {
    let snap = snapshot_files(&e.state.path);
    let (_, bytes) = snap
        .iter()
        .find(|(p, _)| p.file_name().is_some_and(|n| n == "intake.json"))?;
    Some(serde_json::from_slice(bytes).expect("intake.json is valid JSON"))
}

fn claim_json(tags_fragment: &str) -> String {
    format!(
        "{{\n  \"id\": \"{TASK}\",\n  \"title\": \"stub task\",\n  \"status\": \"claimed\",\n  \"hashkey\": \"{HASHKEY}\"{tags_fragment}\n}}\n"
    )
}

#[test]
#[ignore = "RED: stage-4 p3 intake.json does not record the claimed task's tags yet"]
fn tags_in_claim_output_are_recorded_in_intake_json() {
    let (e, _s, out) =
        intake_with_claim_json(&claim_json(",\n  \"tags\": [\"scout\", \"hyp:h-42\"]"));
    assert_eq!(code(&out), Some(0), "intake must succeed: {}", show(&out));
    let link = find_intake_json(&e).expect("intake.json must exist after a successful intake");
    assert_eq!(
        link.get("tags"),
        Some(&serde_json::json!(["scout", "hyp:h-42"])),
        "intake.json must record the claimed task's tags verbatim: {link}"
    );
}

#[test]
#[ignore = "RED: stage-4 p3 intake.json does not record the claimed task's tags yet"]
fn tags_compass_value_is_recorded() {
    let (e, _s, out) = intake_with_claim_json(&claim_json(",\n  \"tags\": [\"compass\"]"));
    assert_eq!(code(&out), Some(0), "intake must succeed: {}", show(&out));
    let link = find_intake_json(&e).expect("intake.json must exist");
    assert_eq!(
        link.get("tags"),
        Some(&serde_json::json!(["compass"])),
        "{link}"
    );
}

fn assert_undetermined_not_empty(e: &Engagement, out: &std::process::Output, what: &str) {
    match find_intake_json(e) {
        // A refusal that records nothing is also a non-empty-set outcome.
        None => assert_ne!(
            code(out),
            Some(0),
            "{what}: exit 0 without any intake.json cannot be right: {}",
            show(out)
        ),
        Some(link) => {
            assert_ne!(
                link.get("tags"),
                Some(&serde_json::json!([])),
                "{what}: undetermined tags must NOT be recorded as an empty set: {link}"
            );
            assert!(
                link.to_string().to_lowercase().contains("undetermined"),
                "{what}: intake.json must say the tags are undetermined: {link}"
            );
        }
    }
}

#[test]
#[ignore = "RED: stage-4 p3 missing tags must be recorded as undetermined, not silently dropped"]
fn missing_tags_field_is_undetermined_not_empty() {
    let (e, _s, out) = intake_with_claim_json(&claim_json(""));
    assert_undetermined_not_empty(&e, &out, "missing tags");
}

#[test]
#[ignore = "RED: stage-4 p3 wrong-typed tags must be recorded as undetermined, not silently dropped"]
fn tags_of_wrong_type_is_undetermined_not_empty() {
    let (e, _s, out) = intake_with_claim_json(&claim_json(",\n  \"tags\": \"scout\""));
    assert_undetermined_not_empty(&e, &out, "string tags");
}

#[test]
#[ignore = "RED: stage-4 p3 non-string tag elements must be recorded as undetermined"]
fn tags_with_non_string_element_is_undetermined_not_empty() {
    let (e, _s, out) = intake_with_claim_json(&claim_json(",\n  \"tags\": [\"scout\", 7]"));
    assert_undetermined_not_empty(&e, &out, "non-string element");
}

/// Guard (passes today and must keep passing): adding tags must not change the
/// existing link fields.
#[test]
fn existing_link_fields_still_recorded_with_tags_present() {
    let (e, _s, out) = intake_with_claim_json(&claim_json(",\n  \"tags\": [\"scout\"]"));
    assert_eq!(code(&out), Some(0), "{}", show(&out));
    let link = find_intake_json(&e).expect("intake.json must exist");
    assert_eq!(
        link.get("task").and_then(|v| v.as_str()),
        Some(TASK),
        "{link}"
    );
    assert_eq!(
        link.get("hashkey").and_then(|v| v.as_str()),
        Some(HASHKEY),
        "{link}"
    );
}
