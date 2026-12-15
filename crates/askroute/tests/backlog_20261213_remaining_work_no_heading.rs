#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (known limitation A5 of fde spec harness-stopwork): a final message
//! that lists the assistant's OWN remaining work in a plain paragraph, with NO
//! remaining-work heading and no AskUserQuestion, is allowed today. It must block.
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml
//! Black-box via `askroute stop` (see stopwork_common).
//!
//! CONSTRAINT (user, askroute): the fix must NOT be a fragile wording heuristic
//! (no growing list of verbs/phrases like 次は / 行います). Structural signals to
//! consider instead: (a) block on OBSERVED open state at Stop time (a pending
//! backlog/in-session item, as R2 hand-off already reads the store) rather than
//! on prose; (b) require an explicit terminal marker (done | handed-off | asking)
//! and treat its absence plus open work as Undetermined -> block; (c) any phrase
//! knowledge lives in the vocab data tables, never inline. Prefer (a).
//! Not covered by this repro: a message with no open store item.
//!
//! Un-ignored 2026-12-16 (backlog 5bb217f9): resolved by the mandatory terminal marker
//! (see backlog_5bb217f9_terminal_marker.rs). Fx::new() has an open store item and
//! this message has no marker, so it must block.
//!
//! Run: cargo test -p askroute --test backlog_20261213_remaining_work_no_heading

mod stopwork_common;
use stopwork_common::*;

#[test]
fn block_remaining_work_plain_paragraph_without_heading() {
    let fx = Fx::new();
    let msg = "実装とテストは完了しました。\n\n次は rollout と backlog の完了記録を行います。";
    assert_block(&fx.stop(msg), "plain paragraph listing own remaining work");
}
