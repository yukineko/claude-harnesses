#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED repro (known limitation A5 of fde spec harness-stopwork): a final message
//! that lists the assistant's OWN remaining work in a plain paragraph, with NO
//! remaining-work heading and no AskUserQuestion, is allowed today. It must block.
//!
//! Spec: /Users/yuki/.local/share/fde-specs/harness-stopwork/specs/harness-stopwork.toml
//! Black-box via `askroute stop` (see stopwork_common).
//!
//! Run: cargo test -p askroute --test backlog_20261213_remaining_work_no_heading -- --ignored

mod stopwork_common;
use stopwork_common::*;

#[test]
#[ignore = "RED(PENDING-ID): remaining work stated in a plain paragraph without a heading is allowed (A5)"]
fn block_remaining_work_plain_paragraph_without_heading() {
    let fx = Fx::new();
    let msg = "実装とテストは完了しました。\n\n次は rollout と backlog の完了記録を行います。";
    assert_block(&fx.stop(msg), "plain paragraph listing own remaining work");
}
