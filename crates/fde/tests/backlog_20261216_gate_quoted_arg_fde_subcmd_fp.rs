// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (observed 2026-12-16): the fde gate denies a Bash command whose quoted
//! ARGUMENT text merely mentions an fde subcommand, e.g.
//! `backlog add --notes '... fde forget ...'`. Verbatim denial:
//! "fde: denied: the Bash command invokes `fde forget`, which is human-only ...".
//! The command runs `backlog`, not `fde`; the words are argument text.
//!
//! Run: `cargo test -p fde --test backlog_20261216_gate_quoted_arg_fde_subcmd_fp -- --ignored`.
//!
//! Related but different (already covered, not this shape): heredoc body (ccf2d449),
//! state path inside a string (fc2514c5), `echo "..fde forget.."` in
//! backlog_20261212_gate_forget_worktree_and_text. Control: the real invocation stays denied.
//!
//! Does not prove: other fde subcommand names or other host commands than `backlog add`.

mod common;
mod deliver_support;
mod forget2_support;

use common::TempRepo;
use forget2_support::*;

#[test]
#[ignore = "RED(9d3aebd5): backlog 2026-12-16 gate false positive, quoted argument mentioning an fde subcommand"]
fn backlog_add_notes_mentioning_fde_subcommand_is_not_an_invocation() {
    let fx = pending();
    let o = TempRepo::new();
    // Premise: a real invocation is denied here.
    assert_denied(
        &bash(&fx, &fx.root, "fde forget"),
        "premise: real invocation",
    );
    for cwd in [&o.root, &fx.root] {
        for cmd in [
            "backlog add --notes 'see fde forget later'",
            "backlog add --title t --notes 'observed: fde forget was denied' --priority p2",
            "backlog add --notes \"see fde forget later\"",
        ] {
            assert_allowed(&bash(&fx, cwd, cmd), cmd);
        }
    }
}
