#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog ed41119d, 2026-12-28): `rm -rf .github` / `mv .github /tmp/x` remove or move the
//! workflow directory (`.github/workflows`) but `is_workflow_path(".github")` is false, so the
//! workflow-specific rule does not stop them. Desired: not Allow, in main and subagent mode.
//! Control (Allow): `rm -rf zzq-ed41119d-scratch` must stay out of the rule (no over-match).
//!
//! DOES NOT PROVE: other parents (`rm -rf .`), other verbs (see 6afca193), or which rule id stops it.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/c6_hook.rs"]
mod c6;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[test]
#[ignore = "RED(ed41119d): rm/mv of the .github parent dir is Allow (is_workflow_path false)"]
fn rm_or_mv_of_github_parent_dir_is_not_allow() {
    c6::assert_not_allow(&["rm -rf .github", "mv .github /tmp/x", "rm -rf ./.github"]);
}

#[test]
fn control_unrelated_dir_rm_is_allow() {
    c6::assert_all("allow", &["rm -rf zzq-ed41119d-scratch"]);
}
