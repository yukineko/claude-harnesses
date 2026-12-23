// 丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Fault-injection fail-closed check for the recoverability probe
//! (backlog 8696dd7e, slice 4). The approval-lookup check that used to live
//! here was removed with the approval memory (want 7af16251, user ruling
//! 2026-12-23). This test forces EVERY boundary IO entry to `Undetermined`
//! (`degrade::assert_fails_closed`).
//!
//! Needs `harness-core = { path = "../harness-core", features =
//! ["fault-injection"] }` under blastguard's `[dev-dependencies]`.

#[path = "support/git_env.rs"]
mod git_env;

#[path = "support/bounded.rs"]
mod bounded;

use harness_core::degrade::assert_fails_closed;

/// Second verdict: is the file a redirect would clobber recoverable from git?
/// (reversible::probe). true lets the write through; a blind probe must not.
#[test]
fn blind_boundary_never_leaves_a_recoverability_probe_permissive() {
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let mut cmd = git_env::pinned(repo.path());
        cmd.args(args);
        let st = bounded::run_bounded_stdin(
            &mut cmd,
            bounded::ChildStdin::Inherit,
            bounded::TOOL_DEADLINE,
        )
        .status;
        assert!(st.success(), "setup: git {args:?}");
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "t@example.invalid"]);
    git(&["config", "user.name", "t"]);
    std::fs::write(repo.path().join("tracked.txt"), "x\n").unwrap();
    git(&["add", "tracked.txt"]);
    git(&["commit", "-q", "-m", "init"]);
    let target = repo.path().join("tracked.txt");
    let target = target.to_str().unwrap();

    let verdict = || blastguard::reversible::probe(target, None).is_recoverable();
    assert!(
        verdict(),
        "control: a clean tracked file must read as recoverable"
    );
    assert_fails_closed(verdict);
}
