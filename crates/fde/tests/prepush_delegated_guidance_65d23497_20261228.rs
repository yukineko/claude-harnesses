#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 65d23497 (DoD-C6, 2026-12-28): the delegated-route
//! BLOCK guidance printed by `.githooks/pre-push` names the verdict only as "a
//! verdict from a verifier agent ... findings non-empty and all resolved", but
//! `fde push-grant --delegated` also refuses unless the verdict has
//! `decision = "push"` and `remote_url` / `ref` / `sha` keys equal to the
//! arguments, and the gate only accepts exactly one `fde push-grant` call.
//! A model following the guidance is refused three times.
//! Desired (row text): the premises line states the required keys and the
//! single-call form.
//! Written by a test author who did not write the implementation.
//! Proves: those words are in the delegated guidance block of the hook source.
//! Does not prove: the hook prints them at runtime or that they are accurate.

fn delegated_block() -> String {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.githooks/pre-push");
    let t = std::fs::read_to_string(&p).unwrap();
    let start = t
        .find(r#"if [ -n "$_pg_deleg" ]; then"#)
        .expect("delegated guidance block start");
    let rest = &t[start..];
    let end = rest
        .find("\n    fi\n")
        .expect("delegated guidance block end");
    rest[..end].to_string()
}

#[test]
fn guidance_names_the_required_verdict_decision_value() {
    let b = delegated_block();
    assert!(
        b.contains("decision") && b.contains("push"),
        "guidance must say the verdict needs decision = \"push\":\n{b}"
    );
    assert!(b.contains("decision"), "no `decision` in guidance:\n{b}");
}

#[test]
fn guidance_names_the_required_verdict_keys() {
    let b = delegated_block();
    // `remote_url` is the key the live refusal names; `ref` / `sha` are written
    // as verdict keys (`ref =` / `sha =`) in the same list.
    assert!(
        b.contains("remote_url"),
        "guidance must name the verdict key remote_url:\n{b}"
    );
    assert!(
        b.contains("remote_url")
            && (b.contains("ref =") || b.contains("`ref`") || b.contains("ref,")),
        "guidance must name the verdict keys remote_url / ref / sha together:\n{b}"
    );
}

#[test]
fn guidance_states_the_single_call_form() {
    let b = delegated_block().to_lowercase();
    assert!(
        b.contains("exactly one") || b.contains("single") || b.contains("alone") || b.contains("単独"),
        "guidance must say the push-grant call is a single standalone call (no `; echo`, no chaining):\n{b}"
    );
}

#[test]
fn guidance_names_refutation_evidence_for_refuted_findings() {
    // check_verdict (push_delegate.rs) needs `resolution` for CONFIRMED /
    // UNVERIFIED findings but `refutation_evidence` for REFUTED ones.
    let b = delegated_block();
    assert!(
        b.contains("refutation_evidence") && b.contains("REFUTED"),
        "guidance must say REFUTED findings need `refutation_evidence`:\n{b}"
    );
    assert!(
        b.contains("resolution") && b.contains("CONFIRMED") && b.contains("UNVERIFIED"),
        "guidance must say CONFIRMED/UNVERIFIED findings need `resolution`:\n{b}"
    );
}
