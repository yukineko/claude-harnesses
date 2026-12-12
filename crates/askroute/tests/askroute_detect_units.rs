#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Implementer's sanity checks for the detector (not the independent R1 proof).

use askroute::detect::judge;
use askroute::vocab::Vocab;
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
    assert!(pending("なぜ落ちたか？\n- 原因 A: 設定\n- 原因 B: 競合"));
    assert!(pending("- A\n- どちらにしますか？"));
    assert!(pending("## 決めてほしいこと\nXをやるか。"));
    assert!(pending("## 決めてほしいこと"));
    assert!(pending("## 決めてほしいこと\nA 案を標準と見なし、B 案は廃止してよいか決めてください。"));
    assert!(pending("## 決めてほしいこと\n急ぎではありません。A と B のどちらで進めるか決めてください。"));
    assert!(pending("## 決めてほしいこと: 移行方式 (前例なし)\nA と B のどちらで進めるか決めてください。"));
    assert!(pending("```\n未閉じ"));
    assert!(pending("「未閉じ 進めますか？"));
}

#[test]
fn nothing_to_decide_forms_allow() {
    assert!(!pending("## 決めてほしいこと\nなし"));
    assert!(!pending("## 決めてほしいこと\n該当なし（すべて自分で決めました）"));
    assert!(!pending("## 決めてほしいこと（なし）"));
    assert!(!pending("## 決めてほしいこと\n特になし（A は採用済み）"));
}
