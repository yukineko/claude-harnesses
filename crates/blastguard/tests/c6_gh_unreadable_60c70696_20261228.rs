#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 60c70696, 2026-12-28): a `gh` call whose GHA subcommand cannot be read
//! (`gh workflow "$S" run`, `gh -R "$R" workflow run`) is an Ask without a rule id
//! (gh_call.rs Undetermined), so the mission filter (subagent mode) can turn it into Allow.
//! Desired: not Allow in subagent mode (and in main mode).
//!
//! DOES NOT PROVE: the readable forms (`gh workflow run x`), which have their own tests.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/c6_hook.rs"]
mod c6;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[test]
#[ignore = "RED(60c70696): gh workflow with an unreadable subcommand is Allow in both modes"]
fn unreadable_gh_workflow_call_is_not_allow() {
    c6::assert_not_allow(&[
        "gh workflow \"$S\" run",
        "gh -R \"$R\" workflow run ci.yml",
        "gh workflow $S run",
    ]);
}
