// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t8 R1: `fde run stall [TARGET]` — 登録済みで未完了の target が停滞しているか
//! （idle = 進捗なし / repeated_failure = 連続失敗）を判定し、JSON を stdout に出す。
//! exit 0 = 停滞なし、1 = 停滞あり、2 = 判定不能。
//!
//! 独立したテスト作成者が書いた（CLAUDE.md §2(a)）。実装者はテストを通すために編集しない。
//! spec: ~/.local/share/fde-specs/fde-t8/specs/fde-t8.toml の R1 と仮定 A1〜A4。
//!
//! 注意: 未実装の `fde run stall` は clap が「unrecognized subcommand」で exit 2 になる。
//! exit 2 を期待するテストがそれで偶然通らないよう、(1) 同じ fixture の正常側を先に
//! exit 0 + `stalled: false` で確かめ、(2) `assert_undetermined` が clap の usage エラーを
//! 弾く。
//!
//! 時刻: 実時刻との差で書けるテストは feature 無し。境界・未来・exact 値は feature
//! `test-clock`（`FDE_TEST_NOW`）が要るので `--features test-clock` が無いと ignore される。

mod common;
mod t8_support;

use std::fs;

use common::{show, snapshot_files, stderr, Engagement};
use serde_json::json;
use t8_support::*;

const OLD: u64 = 7200; // 上限 3600 より十分古い
const FRESH: u64 = 60; // 上限以内（十分内側）

fn approx(got: &serde_json::Value, want: u64, what: &str) {
    let g = got
        .as_u64()
        .unwrap_or_else(|| panic!("{what}: not an unsigned int: {got}"));
    assert!(
        g.abs_diff(want) <= 30,
        "{what}: expected about {want}, got {g}"
    );
}

// ---------------------------------------------------------------------------
// 受入 1: 最後の記録が上限より古い → exit 1、idle
// ---------------------------------------------------------------------------

#[test]
fn ac1_old_last_record_is_idle_stall() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    set_all_recorded_at(&e, now - OLD);
    let out = stall(&e);
    let reasons = assert_stalled(&out, "last record older than the limit");
    let idle = reason_of(&reasons, "idle").unwrap_or_else(|| panic!("idle reason: {reasons:?}"));
    let idle_secs = idle["idle_secs"]
        .as_u64()
        .expect("idle_secs is an unsigned int");
    assert!(
        idle_secs > DEFAULT_LIMIT,
        "idle_secs {idle_secs} must exceed the limit"
    );
    assert!(
        idle.get("since").is_some(),
        "idle reason carries `since`: {idle}"
    );
    let v: serde_json::Value = serde_json::from_str(common::stdout(&out).trim()).unwrap();
    assert_eq!(v["idle_limit_secs"], json!(DEFAULT_LIMIT), "{v}");
    approx(
        &v["last_progress_at"],
        now - OLD,
        "last_progress_at = the last record",
    );
}

// ---------------------------------------------------------------------------
// 受入 2: 同じ target で最後の記録が上限以内 → exit 0
// ---------------------------------------------------------------------------

#[test]
fn ac2_recent_last_record_is_not_stalled() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    set_all_recorded_at(&e, now - FRESH);
    let v = assert_not_stalled(&stall(&e), "last record within the limit");
    assert_eq!(v["idle_limit_secs"], json!(DEFAULT_LIMIT), "{v}");
    approx(
        &v["last_progress_at"],
        now - FRESH,
        "last_progress_at = the last record",
    );
}

/// RED だけでなく GREEN も PASS も進捗に数える（author・セッションは問わない）。
#[test]
fn progress_counts_green_and_pass_records() {
    // R1: 古い RED + 新しい GREEN、R2 は未計測（未完了のまま）。
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    green(&e, "R1");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    edit_records(&e, |i, r| {
        r["recorded_at"] = json!(if i == 0 { now - 5 * OLD } else { now - FRESH });
    });
    assert_not_stalled(&stall(&e), "a fresh GREEN is progress");

    // R1: 古い RED、R2: 新しい PASS。
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    pass(&e, "R2");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    edit_records(&e, |i, r| {
        r["recorded_at"] = json!(if i == 0 { now - 5 * OLD } else { now - FRESH });
    });
    assert_not_stalled(&stall(&e), "a fresh PASS is progress");
}

/// 最後の進捗時刻 = max(登録時刻, 記録)。登録時刻の方が新しければそれが進捗。
#[test]
fn registration_time_counts_when_newer_than_records() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    let now = real_now();
    set_registered_at(&e, now - FRESH);
    set_all_recorded_at(&e, now - 10 * OLD);
    let v = assert_not_stalled(&stall(&e), "registration is newer than the only record");
    approx(
        &v["last_progress_at"],
        now - FRESH,
        "last_progress_at = registered_at",
    );
}

/// 現 epoch でない記録（ratified_head が違う）は数えない。
#[test]
fn records_of_another_epoch_are_not_counted() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    set_all_recorded_at(&e, now - FRESH);
    assert_not_stalled(
        &stall(&e),
        "control: the fresh record is in the current epoch",
    );
    edit_records(&e, |_, r| r["ratified_head"] = json!("a".repeat(40)));
    let reasons = assert_stalled(
        &stall(&e),
        "a fresh record of another epoch is not progress",
    );
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
}

// ---------------------------------------------------------------------------
// 受入 3: 記録が無い target は登録時刻から idle を数える
// ---------------------------------------------------------------------------

#[test]
fn ac3_no_records_counts_idle_from_registration() {
    let e = ratified(&[("R1", "first")]);
    let now = real_now();
    set_registered_at(&e, now - OLD);
    let reasons = assert_stalled(&stall(&e), "registered longer ago than the limit");
    let idle = reason_of(&reasons, "idle").unwrap_or_else(|| panic!("idle reason: {reasons:?}"));
    assert!(
        idle["idle_secs"].as_u64().unwrap() > DEFAULT_LIMIT,
        "{idle}"
    );

    set_registered_at(&e, now - FRESH);
    let v = assert_not_stalled(&stall(&e), "registered within the limit");
    approx(
        &v["last_progress_at"],
        now - FRESH,
        "last_progress_at = registered_at",
    );
}

// ---------------------------------------------------------------------------
// 受入 4: 取り込み記録（imported_from）・recorded_at 無しの記録は数えない
// ---------------------------------------------------------------------------

#[test]
fn ac4_imported_records_are_not_progress() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    red(&e, "R2");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    // 対照: 2 件目が通常の新しい記録なら進捗（停滞なし）。
    edit_records(&e, |i, r| {
        r["recorded_at"] = json!(if i == 0 { now - OLD } else { now - FRESH });
    });
    assert_not_stalled(&stall(&e), "control: a fresh ordinary record");
    // 2 件目を取り込み記録にする: 数えないので古い通常記録だけ → idle。
    edit_records(&e, |i, r| {
        if i == 1 {
            r["imported_from"] = imported_from();
        }
    });
    let reasons = assert_stalled(&stall(&e), "only the old ordinary record counts");
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
}

#[test]
fn records_without_recorded_at_are_not_progress() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    red(&e, "R2");
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    edit_records(&e, |i, r| {
        r["recorded_at"] = json!(if i == 0 { now - OLD } else { now - FRESH });
    });
    assert_not_stalled(&stall(&e), "control: a fresh ordinary record");
    edit_records(&e, |i, r| {
        if i == 1 {
            r.as_object_mut().unwrap().remove("recorded_at");
        }
    });
    let reasons = assert_stalled(&stall(&e), "a record without recorded_at is not progress");
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
}

// ---------------------------------------------------------------------------
// 受入 5: 連続失敗（classify の streak が shrink 閾値）
// ---------------------------------------------------------------------------

#[test]
fn ac5_streak_at_shrink_threshold_is_repeated_failure() {
    let e = ratified(&[("R1", "first")]);
    classify_fail(&e, "R1", 3);
    let reasons = assert_stalled(&stall(&e), "3 identical failures = shrink");
    let rf = reason_of(&reasons, "repeated_failure")
        .unwrap_or_else(|| panic!("repeated_failure reason: {reasons:?}"));
    assert_eq!(rf["req"], json!("R1"), "{rf}");
    assert_eq!(rf["count"], json!(3), "{rf}");
    assert!(
        reason_of(&reasons, "idle").is_none(),
        "a fresh target is not idle: {reasons:?}"
    );
}

#[test]
fn ac5_streak_below_threshold_is_not_repeated_failure() {
    let e = ratified(&[("R1", "first")]);
    classify_fail(&e, "R1", 2);
    assert_not_stalled(
        &stall(&e),
        "2 identical failures are below the shrink threshold",
    );
}

#[test]
fn ac5_streak_of_another_epoch_is_not_repeated_failure() {
    let e = ratified(&[("R1", "first")]);
    classify_fail(&e, "R1", 3);
    let _ = assert_stalled(&stall(&e), "control: the current-epoch streak stalls");
    let p = streak_path(&e);
    let mut v = read_json(&p);
    v["epoch"] = json!(format!("{}:other-fingerprint", "b".repeat(40)));
    write_json(&p, &v);
    assert_not_stalled(&stall(&e), "a streak of another epoch is not reported");
}

/// repeated_failure と idle は両方出うる（reasons は複数）。
#[test]
fn both_reasons_can_appear_together() {
    let e = ratified(&[("R1", "first")]);
    classify_fail(&e, "R1", 3);
    let now = real_now();
    set_registered_at(&e, now - OLD);
    set_all_recorded_at(&e, now - OLD);
    let reasons = assert_stalled(&stall(&e), "idle and repeated failure");
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
    assert!(
        reason_of(&reasons, "repeated_failure").is_some(),
        "{reasons:?}"
    );
}

// ---------------------------------------------------------------------------
// 受入 6: streak 記録が壊れている → exit 2（無いのは「連続失敗なし」）
// ---------------------------------------------------------------------------

#[test]
fn ac6_corrupt_streak_is_undetermined() {
    let e = ratified(&[("R1", "first")]);
    assert!(!streak_path(&e).exists(), "fixture: no streak yet");
    assert_not_stalled(
        &stall(&e),
        "control: a missing streak is no repeated failure",
    );
    fs::write(streak_path(&e), "{{{ this is not json").unwrap();
    assert_undetermined(&stall(&e), "a corrupt streak file");
}

// ---------------------------------------------------------------------------
// 受入 7: 完了済み target は停滞なし。stall は review entry を記録しない
// ---------------------------------------------------------------------------

#[test]
fn ac7_completed_target_is_not_stalled_and_records_nothing() {
    let e = ratified(&[("R1", "first")]);
    complete(&e, &["R1"]);
    // 完了していなければ idle 停滞になる古さにする。
    let now = real_now();
    set_registered_at(&e, now - 10 * OLD);
    set_all_recorded_at(&e, now - 5 * OLD);
    let before = snapshot_files(&e.state.path);
    let out = stall(&e);
    assert_not_stalled(&out, "a completed target");
    let after = snapshot_files(&e.state.path);
    assert_eq!(before, after, "stall must not write any state file");
    assert!(
        !target_dir(&e).join("review-entry.json").exists(),
        "stall must not record the completion review entry"
    );
}

// ---------------------------------------------------------------------------
// 受入 8: 未登録 → exit 2、stderr に `is not registered`
// ---------------------------------------------------------------------------

#[test]
fn ac8_unregistered_target_is_undetermined() {
    let e = Engagement::new(&[("R1", "first")]);
    let out = stall(&e);
    assert_undetermined(&out, "unregistered target");
    assert!(
        stderr(&out).contains("is not registered"),
        "stderr must say `is not registered`: {}",
        show(&out)
    );
}

// ---------------------------------------------------------------------------
// 受入 9: 未批准は登録時刻だけで idle。批准済みで epoch 不明（批准記録が壊れている）→ exit 2
// ---------------------------------------------------------------------------

#[test]
fn ac9_unratified_target_counts_idle_from_registration() {
    let e = registered(&[("R1", "first")]);
    let now = real_now();
    set_registered_at(&e, now - OLD);
    let reasons = assert_stalled(&stall(&e), "unratified, registered long ago");
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
    assert!(
        reason_of(&reasons, "repeated_failure").is_none(),
        "{reasons:?}"
    );

    set_registered_at(&e, now - FRESH);
    assert_not_stalled(&stall(&e), "unratified, registered recently");
}

#[test]
fn ac9_ratified_but_epoch_unknown_is_undetermined() {
    let e = ratified(&[("R1", "first")]);
    assert_not_stalled(&stall(&e), "control: intact ratification");
    fs::write(target_dir(&e).join("ratification.json"), "{{{ not json").unwrap();
    assert_undetermined(&stall(&e), "a corrupt ratification record");
}

// ---------------------------------------------------------------------------
// 受入 10: 台帳が壊れている → exit 2
// ---------------------------------------------------------------------------

#[test]
fn ac10_corrupt_ledger_is_undetermined() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    assert_not_stalled(&stall(&e), "control: intact ledger");
    fs::write(target_dir(&e).join("evidence.json"), "{{{ not json").unwrap();
    assert_undetermined(&stall(&e), "a corrupt ledger");
}

// ---------------------------------------------------------------------------
// 登録時刻が無い・読めない → exit 2
// ---------------------------------------------------------------------------

#[test]
fn missing_or_unreadable_registered_at_is_undetermined() {
    let e = ratified(&[("R1", "first")]);
    assert_not_stalled(&stall(&e), "control: intact registration");

    remove_registered_at(&e);
    assert_undetermined(&stall(&e), "registered_at missing");

    set_registered_at_raw(&e, json!("yesterday"));
    assert_undetermined(&stall(&e), "registered_at is a string");

    set_registered_at_raw(&e, json!(-5));
    assert_undetermined(&stall(&e), "registered_at is negative");

    fs::write(target_dir(&e).join("registration.json"), "{{{ not json").unwrap();
    assert_undetermined(&stall(&e), "registration.json is corrupt");
}

// ---------------------------------------------------------------------------
// 受入 10（時刻）/ 11: test-clock（feature 要）
// ---------------------------------------------------------------------------

const T: u64 = 1_800_000_000;

#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn ac10_last_progress_in_the_future_is_undetermined() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    set_registered_at(&e, T - 100);
    set_all_recorded_at(&e, T - 50);
    assert_not_stalled(&stall_with(&e, Some(T)), "control: progress is in the past");
    assert_undetermined(
        &stall_with(&e, Some(T - 1000)),
        "the last record is later than now",
    );
}

#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn ac10_registered_at_in_the_future_is_undetermined() {
    let e = registered(&[("R1", "first")]);
    set_registered_at(&e, T);
    assert_not_stalled(
        &stall_with(&e, Some(T + 10)),
        "control: registered in the past",
    );
    assert_undetermined(
        &stall_with(&e, Some(T - 1000)),
        "registered_at is later than now",
    );
}

/// 「上限を超えた」= 経過が上限より大きい。ちょうど上限は停滞でない。
#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn idle_boundary_is_strictly_greater_than_the_limit() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    set_registered_at(&e, T - 100_000);
    set_all_recorded_at(&e, T - DEFAULT_LIMIT);
    let v = assert_not_stalled(&stall_with(&e, Some(T)), "idle == limit is not stalled");
    assert_eq!(v["last_progress_at"], json!(T - DEFAULT_LIMIT), "{v}");
    assert_eq!(v["idle_limit_secs"], json!(DEFAULT_LIMIT), "{v}");

    set_all_recorded_at(&e, T - DEFAULT_LIMIT - 1);
    let out = stall_with(&e, Some(T));
    let reasons = assert_stalled(&out, "idle == limit + 1 is stalled");
    let idle = reason_of(&reasons, "idle").unwrap();
    assert_eq!(idle["idle_secs"], json!(DEFAULT_LIMIT + 1), "{idle}");
    let v: serde_json::Value = serde_json::from_str(common::stdout(&out).trim()).unwrap();
    assert_eq!(v["last_progress_at"], json!(T - DEFAULT_LIMIT - 1), "{v}");
}

/// 登録時刻と record が両方あれば新しい方が `last_progress_at`（exact）。
#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn last_progress_is_the_max_of_registration_and_records_exact() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    red(&e, "R2");
    set_registered_at(&e, T - 500);
    edit_records(&e, |i, r| {
        r["recorded_at"] = json!(if i == 0 { T - 9000 } else { T - 300 });
    });
    let v = assert_not_stalled(&stall_with(&e, Some(T)), "newest record 300s ago");
    assert_eq!(v["last_progress_at"], json!(T - 300), "{v}");
    set_registered_at(&e, T - 100);
    let v = assert_not_stalled(&stall_with(&e, Some(T)), "registration newer than records");
    assert_eq!(v["last_progress_at"], json!(T - 100), "{v}");
}

// ---------------------------------------------------------------------------
// 受入 11: 既定ビルドでは FDE_TEST_NOW は無視される
// ---------------------------------------------------------------------------

/// FDE_TEST_NOW を遠い未来にしても、新しく記録した target は停滞にならない
/// （環境変数が効くなら経過が巨大になり idle 停滞になる）。
#[test]
#[cfg_attr(feature = "test-clock", ignore = "default build only")]
fn ac11_default_build_ignores_fde_test_now() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    let far_future = real_now() + 10 * 365 * 86_400;
    let v = assert_not_stalled(
        &stall_with(&e, Some(far_future)),
        "FDE_TEST_NOW must be ignored by the default build",
    );
    assert!(
        v["last_progress_at"].as_u64().unwrap() <= real_now() + 5,
        "last_progress_at is a real record time: {v}"
    );
}

/// 対の確認: feature 有りなら FDE_TEST_NOW が効く（同じ fixture が idle になる）。
#[test]
#[cfg_attr(not(feature = "test-clock"), ignore = "needs --features test-clock")]
fn ac11_test_clock_build_honours_fde_test_now() {
    let e = ratified(&[("R1", "first"), ("R2", "second")]);
    red(&e, "R1");
    let far_future = real_now() + 10 * 365 * 86_400;
    let reasons = assert_stalled(
        &stall_with(&e, Some(far_future)),
        "FDE_TEST_NOW is honoured",
    );
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
}
