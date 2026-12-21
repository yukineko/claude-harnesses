#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §6 tests 3-4 as read by §8.2: `want add` in a
//! LINKED worktree writes that worktree's `.backlog/wants.toml`; the same write
//! in the PRIMARY working tree is refused like every other backlog write
//! (tests/store_worktree_boundary.rs: non-zero exit, nothing created, stderr
//! tells the caller to use a worktree).

mod want_support;
use want_support::*;

#[test]
fn add_in_linked_worktree_writes_that_worktrees_wants_toml() {
    let fx = fixture();
    let (code, out, err) = want_add(&fx, &fx.linked, "from the worktree");
    assert_eq!(
        code, 0,
        "worktree write must succeed; out={out:?} err={err:?}"
    );
    let body = std::fs::read_to_string(wants_path(&fx.linked))
        .expect("wants.toml must be written inside the linked worktree");
    assert!(body.contains("from the worktree"), "{body}");
    assert!(
        !wants_path(&fx.primary).exists(),
        "the primary tree only receives merges; nothing may be written there"
    );
}

#[test]
fn add_from_primary_working_tree_is_refused_and_writes_nothing() {
    let fx = fixture();
    // Positive control: the very same command succeeds from the linked worktree,
    // so a non-zero exit below cannot be "unknown subcommand".
    let (code, out, err) = want_add(&fx, &fx.linked, "control");
    assert_eq!(code, 0, "control add must succeed; out={out:?} err={err:?}");

    let (code, out, err) = want_add(&fx, &fx.primary, "from primary");
    assert_ne!(
        code, 0,
        "write from the primary tree must be refused; out={out:?} err={err:?}"
    );
    assert!(
        !wants_path(&fx.primary).exists(),
        "refused add must not create wants.toml in the primary tree"
    );
    assert!(
        err.to_lowercase().contains("worktree"),
        "the error must tell the caller to run from a linked worktree; stderr={err:?}"
    );
}
