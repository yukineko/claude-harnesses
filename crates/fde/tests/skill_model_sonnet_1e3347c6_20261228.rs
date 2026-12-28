#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro for backlog 1e3347c6 (DoD-C6, 2026-12-28): the fde skill tells the
//! model to launch a test agent in (c) RED and an implementation agent in (d)
//! fix, but never says the agent must be started with `model: sonnet`
//! (modelguard denies the launch otherwise). The section text lives in
//! `skills/fde/references/c-d-red-fix.md` (pointer in SKILL.md, see
//! tests/common/skill_doc.rs).
//! Written by a test author who did not write the implementation.
//! Proves: the word `sonnet` appears in each of the (c) and (d) sections.
//! Does not prove: that the wording is correct or that modelguard accepts it.

mod common;

fn sections() -> (String, String) {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("skills/fde/references/c-d-red-fix.md");
    let t = std::fs::read_to_string(&p).unwrap();
    let c_start = t.find("## (c) RED").expect("(c) heading");
    let d_start = t.find("## (d) fix").expect("(d) heading");
    assert!(c_start < d_start, "section order");
    let d_end = t[d_start + 1..]
        .find("\n## ")
        .map(|i| d_start + 1 + i)
        .unwrap_or(t.len());
    (
        t[c_start..d_start].to_string(),
        t[d_start..d_end].to_string(),
    )
}

#[test]
#[ignore = "RED(1e3347c6): fde skill (c)/(d) do not state model sonnet"]
fn section_c_red_states_the_sonnet_model_requirement() {
    let (c, _) = sections();
    assert!(
        c.to_lowercase().contains("sonnet"),
        "(c) RED must state that the test agent is launched with model sonnet"
    );
}

#[test]
#[ignore = "RED(1e3347c6): fde skill (c)/(d) do not state model sonnet"]
fn section_d_fix_states_the_sonnet_model_requirement() {
    let (_, d) = sections();
    assert!(
        d.to_lowercase().contains("sonnet"),
        "(d) fix must state that the implementation agent is launched with model sonnet"
    );
}
