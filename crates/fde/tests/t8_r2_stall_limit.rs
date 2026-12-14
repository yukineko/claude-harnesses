// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde-t8 R2: idle 上限。既定 3600 秒。人間が target.toml の `[stall] idle_secs = N` で変える。
//! 有効範囲 300〜86400 の整数（両端を含む）。範囲外・整数でない・`stall` が表でない値は
//! 判定不能（exit 2）で、既定値へ倒さない。`[stall]` を持つ target.toml でも他のコマンドは失敗しない。
//!
//! 独立したテスト作成者が書いた（CLAUDE.md §2(a)）。実装者はテストを通すために編集しない。
//! 時刻は実時刻との差（十分な余白つき）で作るので feature `test-clock` は要らない。
//!
//! 未実装の `fde run stall` は clap が exit 2 にする。exit 2 のテストが偶然通らないよう、
//! 各ケースの前に「有効な設定で exit 0 + `idle_limit_secs`」を確かめ、
//! `assert_undetermined` が clap の usage エラーを弾く。

mod common;
mod t8_support;

use common::{code, show, Engagement};
use serde_json::json;
use t8_support::*;

/// 批准済み・記録なし・登録が `age` 秒前の target。
fn target_aged(age: u64) -> Engagement {
    let e = ratified(&[("R1", "first")]);
    set_registered_at(&e, real_now() - age);
    e
}

// ---------------------------------------------------------------------------
// 受入 1: target.toml が無い・[stall] が無いとき 3600
// ---------------------------------------------------------------------------

#[test]
fn ac1_default_limit_without_target_toml() {
    let e = target_aged(60);
    assert!(
        !target_dir(&e).join("target.toml").exists(),
        "fixture: no target.toml"
    );
    let v = assert_not_stalled(&stall(&e), "no target.toml");
    assert_eq!(v["idle_limit_secs"], json!(3600), "{v}");
}

#[test]
fn ac1_default_limit_without_stall_table() {
    let e = target_aged(60);
    write_target_toml(&e, "# a human's setting, no [stall] table here\n");
    let v = assert_not_stalled(&stall(&e), "target.toml without [stall]");
    assert_eq!(v["idle_limit_secs"], json!(3600), "{v}");
}

/// `[stall]` はあるが `idle_secs` が無い → 既定 3600。
#[test]
fn ac1_default_limit_with_empty_stall_table() {
    let e = target_aged(60);
    write_target_toml(&e, "[stall]\n");
    let v = assert_not_stalled(&stall(&e), "[stall] without idle_secs");
    assert_eq!(v["idle_limit_secs"], json!(3600), "{v}");
}

// ---------------------------------------------------------------------------
// 受入 2: idle_secs = 600 は上限 600 になり、判定もそれに従う
// ---------------------------------------------------------------------------

#[test]
fn ac2_idle_secs_600_sets_the_limit_and_the_judgement() {
    // 登録が 700 秒前: 上限 600 なら停滞、既定 3600 なら停滞でない。
    let e = target_aged(700);
    let v = assert_not_stalled(&stall(&e), "control: the default limit 3600 tolerates 700s");
    assert_eq!(v["idle_limit_secs"], json!(3600), "{v}");
    write_target_toml(&e, "[stall]\nidle_secs = 600\n");
    let out = stall(&e);
    let reasons = assert_stalled(&out, "limit 600 with 700s idle");
    let idle = reason_of(&reasons, "idle").unwrap();
    assert!(idle["idle_secs"].as_u64().unwrap() > 600, "{idle}");
    let v: serde_json::Value = serde_json::from_str(common::stdout(&out).trim()).unwrap();
    assert_eq!(v["idle_limit_secs"], json!(600), "{v}");

    // 登録が 500 秒前なら 600 以内で停滞でない。
    let e = target_aged(500);
    write_target_toml(&e, "[stall]\nidle_secs = 600\n");
    let v = assert_not_stalled(&stall(&e), "limit 600 with 500s idle");
    assert_eq!(v["idle_limit_secs"], json!(600), "{v}");
}

// ---------------------------------------------------------------------------
// 受入 3: 300 と 86400 は受け付ける（両端を含む）
// ---------------------------------------------------------------------------

#[test]
fn ac3_lower_bound_300_is_accepted() {
    let e = target_aged(60);
    write_target_toml(&e, "[stall]\nidle_secs = 300\n");
    let v = assert_not_stalled(&stall(&e), "idle_secs = 300");
    assert_eq!(v["idle_limit_secs"], json!(300), "{v}");
    // 上限 300 が判定にも効く: 登録が 400 秒前なら停滞。
    set_registered_at(&e, real_now() - 400);
    let reasons = assert_stalled(&stall(&e), "limit 300 with 400s idle");
    assert!(reason_of(&reasons, "idle").is_some(), "{reasons:?}");
}

#[test]
fn ac3_upper_bound_86400_is_accepted() {
    let e = target_aged(60);
    write_target_toml(&e, "[stall]\nidle_secs = 86400\n");
    let v = assert_not_stalled(&stall(&e), "idle_secs = 86400");
    assert_eq!(v["idle_limit_secs"], json!(86400), "{v}");
    // 上限 86400 が判定にも効く: 登録が 2 時間前でも停滞でない。
    set_registered_at(&e, real_now() - 7200);
    assert_not_stalled(&stall(&e), "limit 86400 with 2h idle");
}

// ---------------------------------------------------------------------------
// 受入 4: 範囲外・整数でない・表でない → exit 2（各 1 テスト。既定値へ倒さない）
// ---------------------------------------------------------------------------

/// 有効な設定の対照 → 無効な設定で exit 2。無効設定では 1 つも `stalled` 判定を出さない
/// （既定値 3600 に倒すと 60 秒前の登録は exit 0 になる → それを弾く）。
fn assert_invalid_limit(toml_text: &str) {
    let e = target_aged(60);
    write_target_toml(&e, "[stall]\nidle_secs = 600\n");
    assert_not_stalled(&stall(&e), "control: a valid limit");
    write_target_toml(&e, toml_text);
    assert_undetermined(&stall(&e), &format!("invalid limit config {toml_text:?}"));
    // 古い登録（既定値なら停滞）でも exit 1 にはならず exit 2 のまま。
    set_registered_at(&e, real_now() - 100_000);
    assert_undetermined(
        &stall(&e),
        &format!("invalid config {toml_text:?} on an old target"),
    );
}

#[test]
fn ac4_299_is_undetermined() {
    assert_invalid_limit("[stall]\nidle_secs = 299\n");
}

#[test]
fn ac4_86401_is_undetermined() {
    assert_invalid_limit("[stall]\nidle_secs = 86401\n");
}

#[test]
fn ac4_negative_is_undetermined() {
    assert_invalid_limit("[stall]\nidle_secs = -5\n");
}

#[test]
fn ac4_float_is_undetermined() {
    assert_invalid_limit("[stall]\nidle_secs = 600.0\n");
}

#[test]
fn ac4_string_is_undetermined() {
    assert_invalid_limit("[stall]\nidle_secs = \"x\"\n");
}

#[test]
fn ac4_stall_not_a_table_is_undetermined() {
    assert_invalid_limit("stall = 5\n");
}

/// その他の型（真偽値・配列）も読めない値 → 判定不能。
#[test]
fn ac4_other_types_are_undetermined() {
    assert_invalid_limit("[stall]\nidle_secs = true\n");
    assert_invalid_limit("[stall]\nidle_secs = [600]\n");
}

// ---------------------------------------------------------------------------
// 受入 5: [stall] を持つ target.toml でも他のコマンドの読み取りは失敗しない
// ---------------------------------------------------------------------------

#[test]
fn ac5_evidence_red_works_with_a_stall_table() {
    let e = ratified(&[("R1", "first")]);
    write_target_toml(&e, "[stall]\nidle_secs = 600\n");
    let flag = e.spec_dir.path.join("flag-R1");
    let cmd = format!("test -f {}", flag.to_str().unwrap());
    let out = e.fde(&["evidence", "red", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(
        code(&out),
        Some(0),
        "evidence red with [stall]: {}",
        show(&out)
    );
    std::fs::write(&flag, "").unwrap();
    let out = e.fde(&["evidence", "green", "--req", "R1", "--cmd", &cmd]);
    assert_eq!(
        code(&out),
        Some(0),
        "evidence green with [stall]: {}",
        show(&out)
    );
}
