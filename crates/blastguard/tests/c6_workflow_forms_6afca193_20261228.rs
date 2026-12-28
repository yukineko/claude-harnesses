#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (backlog 6afca193, 2026-12-28): Bash forms that change workflow files
//! (`.github/workflows/*`) other than a plain redirect/rm: cp into .github, git mv, truncate,
//! dd of=, chmod, patch. Desired: not Allow (main and subagent). Overlaps ed41119d (rm/mv of the
//! parent dir, in c6_workflow_dir_ed41119d_20261228.rs).
//!
//! DOES NOT PROVE: curl -o / tar -C / find -delete / xargs rm forms from the same row (not probed
//! here), nor which rule id fires.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/c6_hook.rs"]
mod c6;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[test]
#[ignore = "RED(6afca193): git mv/truncate/dd/chmod/patch/cp -r on workflow files are Allow"]
fn workflow_changing_forms_are_not_allow() {
    c6::assert_not_allow(&[
        "cp -r a .github",
        "cp a .github/workflows/ci.yml",
        "git mv a .github/workflows/ci.yml",
        "truncate -s 0 .github/workflows/ci.yml",
        "dd if=a of=.github/workflows/ci.yml",
        "chmod 777 .github/workflows/ci.yml",
        "patch .github/workflows/ci.yml fix.patch",
    ]);
}
