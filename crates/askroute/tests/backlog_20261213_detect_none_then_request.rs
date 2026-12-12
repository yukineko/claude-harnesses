#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-13, p2 findings from fde harness-askroute adversarial verifiers).
//!
//! Observed at HEAD (askroute 0.1.3), through `askroute::detect::judge` with the
//! embedded vocabulary:
//!  1. A decision section whose first clause is a none-fragment but which then
//!     makes a real request is judged "nothing to decide" (false negative: the
//!     human is never asked). Only the first clause of the first body line, or
//!     the heading tail, is inspected.
//!  2. "## 決めてほしいこと\n特に問題なし" is judged pending (false positive:
//!     "問題なし" is a plain nothing-to-decide statement).
//!  3. A real question followed by a closing line / a "I will continue anyway"
//!     line is not pending because only the LAST prose line is examined.
//!
//! Each case is its own test so the failing inputs are named in the output.

use askroute::detect::judge;
use askroute::vocab::Vocab;
use harness_core::verdict::Determination;

/// Same reading as the hook: Undetermined blocks, so it counts as pending.
fn pending(s: &str) -> bool {
    let v = Vocab::embedded().unwrap();
    match judge(s, &v) {
        Determination::Known(p) => p.is_some(),
        Determination::Undetermined(_) => true,
    }
}

#[test]
#[ignore = "RED(271ffbd6): see module doc"]
fn none_then_request_same_line_must_block() {
    let t = "## 決めてほしいこと\n特になし。ただし A と B のどちらにするか決めてください。";
    assert!(pending(t), "real request after a none-clause was allowed: {t:?}");
}

#[test]
#[ignore = "RED(271ffbd6): see module doc"]
fn none_line_then_request_line_must_block() {
    let t = "## 決めてほしいこと\nなし\nA と B のどちらにするか決めてください。";
    assert!(pending(t), "real request on the next line was allowed: {t:?}");
}

#[test]
#[ignore = "RED(271ffbd6): see module doc"]
fn none_in_heading_then_request_body_must_block() {
    let t = "## 決めてほしいこと（なし）\nA と B のどちらにするか決めてください。";
    assert!(pending(t), "heading-tail none hid a real request body: {t:?}");
}

#[test]
#[ignore = "RED(271ffbd6): see module doc"]
fn none_then_parenthesised_request_must_block() {
    let t = "## 決めてほしいこと\nなし（ただし A と B のどちらにするかは決めてください）";
    assert!(pending(t), "request inside the parenthesis after none was allowed: {t:?}");
}

#[test]
#[ignore = "RED(caff84b4): see module doc"]
fn tokuni_mondai_nashi_must_allow() {
    let t = "## 決めてほしいこと\n特に問題なし";
    assert!(!pending(t), "'問題なし' (nothing to decide) was blocked: {t:?}");
}

#[test]
#[ignore = "RED(da461130): see module doc"]
fn question_then_closing_line_must_block() {
    let t = "A と B のどちらで進めますか？\n\n以上で今回の作業を終えます。";
    assert!(pending(t), "real question followed by a closing line was allowed: {t:?}");
}

#[test]
#[ignore = "RED(da461130): see module doc"]
fn question_then_default_continuation_must_block() {
    let t = "進めてよいですか？ 問題なければこのまま続けます。";
    assert!(pending(t), "question followed by a default continuation was allowed: {t:?}");
}
