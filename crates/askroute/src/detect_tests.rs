#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Implementer's sanity checks for the detector (not the independent R1 proof).

use crate::detect::judge;
use crate::vocab::Vocab;
use harness_core::verdict::Determination;

fn pending(s: &str) -> bool {
    let v = Vocab::embedded().unwrap();
    match judge(s, &v) {
        Determination::Known(p) => p.is_some(),
        Determination::Undetermined(_) => true,
    }
}

#[test]
fn answered_rhetorical_question_is_not_pending() {
    assert!(!pending("## 原因\nなぜ落ちたか？ 原因は X でした。"));
    assert!(!pending("なぜ落ちたか？\n原因は X でした。"));
}

#[test]
fn quote_fence_and_blockquote_are_excluded() {
    assert!(!pending("> 進めますか？"));
    assert!(!pending("引用です。\n```\n進めますか？\n```\n以上です。"));
    assert!(!pending("「進めますか？」と聞かれました。完了です。"));
    assert!(!pending("`a?` を直しました。"));
}

#[test]
fn real_questions_and_ambiguity_block() {
    assert!(pending("進めますか？"));
    assert!(pending("どちらにしますか？\n- A\n- B"));
    assert!(pending("## 決めてほしいこと\nXをやるか。"));
    assert!(!pending("## 決めてほしいこと\nなし"));
    assert!(pending("```\n未閉じ"));
    assert!(pending("「未閉じ 進めますか？"));
}
