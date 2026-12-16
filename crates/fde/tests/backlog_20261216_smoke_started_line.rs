// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! backlog TBD: smoke 要件が満たされたとき `fde report` に `起動確認: 満たした (R<id> の GREEN)`
//! の行が出ない（出るのは「人間が外した」「課題の種類が無い」等だけで、満たされたことが
//! 間接的にしか読めない）。
//!
//! (1) RED: type: web で smoke 要件が RED→GREEN のとき、report に
//!     `起動確認: 満たした (R2 の GREEN)` が出る。
//! (2) 回帰ガード（ignore 無し）: smoke 未達の既存表示、type: harness、`[smoke] required = false`
//!     では `起動確認: 満たした` が出ない。人間が外した場合は既存行のまま。
//!
//! 実装者とは別の独立したテスト作者が書く。
//!
//! Run: `cargo test -p fde --test backlog_20261216_smoke_started_line`

mod change_support;
mod common;
mod deliver_support;
mod t11_completion_support;

use change_support::{Ch, Mode};
use common::{code, show};
use t11_completion_support::*;

const SATISFIED_PREFIX: &str = "起動確認: 満たした";

#[test]
fn smoke_green_report_says_the_smoke_was_satisfied() {
    let ch = target(&["R1", "R2"], Some("web"), &["R2"]);
    ch.done("R1", "a");
    ch.done("R2", "b");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "report is complete: {}", show(&r));
    let t = both(&r);
    assert!(
        t.contains("起動確認: 満たした (R2 の GREEN)"),
        "report names the satisfied smoke requirement: {}",
        show(&r)
    );
}

#[test]
fn control_unmet_smoke_keeps_its_existing_display_and_has_no_satisfied_line() {
    let ch = target(&["R1", "R2"], Some("web"), &["R2"]);
    ch.done("R1", "a");
    ch.red("R2", "b");
    let r = ch.report();
    assert_eq!(
        code(&r),
        Some(1),
        "smoke RED only is incomplete: {}",
        show(&r)
    );
    let t = both(&r);
    assert!(
        t.contains("smoke") && t.contains("GREEN"),
        "the existing 'smoke GREEN missing' message stays: {}",
        show(&r)
    );
    assert!(
        !t.contains(SATISFIED_PREFIX),
        "no satisfied line: {}",
        show(&r)
    );
}

#[test]
fn control_harness_report_has_no_satisfied_line() {
    let ch = target(&["R1"], Some("harness"), &[]);
    ch.done("R1", "a");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "harness complete: {}", show(&r));
    assert!(!both(&r).contains(SATISFIED_PREFIX), "{}", show(&r));
}

#[test]
fn control_human_off_shows_human_off_line_and_no_satisfied_line() {
    let ch = target(&["R1"], Some("web"), &[]);
    ch.done("R1", "a");
    write_target_toml(&ch, "[smoke]\nrequired = false\n");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "human-off complete: {}", show(&r));
    let t = both(&r);
    assert!(
        t.contains(HUMAN_OFF_LINE),
        "human-off line stays: {}",
        show(&r)
    );
    assert!(!t.contains(SATISFIED_PREFIX), "{}", show(&r));
}

#[test]
fn smoke_green_line_names_the_green_smoke_requirement_id() {
    // smoke は R3（R2 ではない）。id は GREEN の smoke 要件と一致する。
    let ch = target(&["R1", "R2", "R3"], Some("web"), &["R3"]);
    ch.done("R1", "a");
    ch.done("R2", "b");
    ch.done("R3", "c");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "complete: {}", show(&r));
    let t = both(&r);
    assert!(
        t.contains("起動確認: 満たした (R3 の GREEN)"),
        "names R3: {}",
        show(&r)
    );
    assert!(!t.contains("満たした (R2 の GREEN)"), "{}", show(&r));
}

#[test]
fn several_green_smoke_requirements_name_the_first_in_spec_order() {
    let ch = target(&["R1", "R2", "R3"], Some("web"), &["R2", "R3"]);
    ch.done("R1", "a");
    // GREEN の記録順は R3 が先（spec 順は R2 が先）。
    ch.done("R3", "c");
    ch.done("R2", "b");
    let r = ch.report();
    assert_eq!(code(&r), Some(0), "complete: {}", show(&r));
    let t = both(&r);
    assert!(
        t.contains("起動確認: 満たした (R2 の GREEN)"),
        "first in spec order is R2: {}",
        show(&r)
    );
    assert!(!t.contains("満たした (R3 の GREEN)"), "{}", show(&r));
}

#[test]
fn smoke_requirement_without_any_evidence_has_no_satisfied_line() {
    let ch = target(&["R1", "R2"], Some("web"), &["R2"]);
    ch.done("R1", "a");
    let r = ch.report();
    assert_eq!(
        code(&r),
        Some(1),
        "smoke without evidence is incomplete: {}",
        show(&r)
    );
    let t = both(&r);
    assert!(
        t.contains("smoke") && t.contains("GREEN"),
        "existing unmet display stays: {}",
        show(&r)
    );
    assert!(!t.contains(SATISFIED_PREFIX), "{}", show(&r));
}

#[test]
fn smoke_green_of_an_earlier_epoch_is_not_called_satisfied() {
    // 現 epoch に GREEN が出る契約（R2 test）が成り立つ前提の fixture で、
    // spec を編集して再批准すると epoch が進む。古い GREEN を満たしたと言わない。
    let sp = spec(&["R1", "R2"], Some("web"), &["R2"]);
    let ch = Ch::new(Mode::Delegated, &sp);
    ch.done("R1", "a");
    ch.done("R2", "b");
    let before = ch.report();
    assert_eq!(
        code(&before),
        Some(0),
        "premise: complete first: {}",
        show(&before)
    );
    assert!(
        both(&before).contains("起動確認: 満たした (R2 の GREEN)"),
        "premise: satisfied line shows in the current epoch: {}",
        show(&before)
    );
    ch.set_spec(&sp.set_statement("R2", "a property, edited"));
    let out = ch.ratify();
    assert_eq!(code(&out), Some(0), "premise: re-ratify: {}", show(&out));
    let r = ch.report();
    assert!(
        !both(&r).contains(SATISFIED_PREFIX),
        "an earlier epoch's GREEN is not satisfied: {}",
        show(&r)
    );
}
