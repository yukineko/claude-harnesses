#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED regression test (backlog; fde-multisession verdict-7 finding M7 whose
//! `holder_tests.rs` header wording was deferred to p2). Written by the test
//! author, not the implementer.
//! Run: `cargo test -p fde --test backlog_20261213_holder_tests_wording`.
//!
//! The module header of `src/evidence/holder_tests.rs` says "macOS refuses a
//! sandbox inside a sandbox". The verifier's M7 (CONFIRMED) found that
//! over-generalized: what was observed is that fde's GENERATED outer profile
//! refuses the nested `sandbox_apply` ("Operation not permitted", preflight
//! exit 71), not that macOS refuses every nesting. CLAUDE.md section 4: prose
//! that disagrees with the observed behaviour is a trap for the next reviewer.
//!
//! This proves only the wording (the sentence is gone and the refusal is
//! attributed to fde's generated profile), not that the sandbox claim is true.

use std::path::PathBuf;

fn header() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/evidence/holder_tests.rs");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    text.lines()
        .take_while(|l| l.starts_with("//!") || l.starts_with("#!["))
        .map(|l| l.trim_start_matches("//!"))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
#[ignore = "RED(f3e711a8): holder_tests header wording"]
fn header_does_not_claim_macos_refuses_every_nested_sandbox() {
    let h = header();
    assert!(
        !h.contains("macOS refuses a sandbox inside a sandbox"),
        "over-generalized claim (M7) still in the header:\n{h}"
    );
}

#[test]
#[ignore = "RED(f3e711a8): holder_tests header wording"]
fn header_attributes_the_refusal_to_fdes_generated_profile() {
    let h = header();
    assert!(
        h.contains("generated") && h.contains("profile"),
        "the header must say that fde's generated profile refuses the nested sandbox:\n{h}"
    );
}
