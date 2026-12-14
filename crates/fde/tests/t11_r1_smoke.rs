// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t11 R1（`kind = "smoke"` の要件と、CMD 実行の枠: プロセスグループ・PID 名前空間・上限時間）の
//! 契約テスト。黒箱で `begin` / `evidence red|green|pass` / `report` を叩く。
//!
//! 契約の正: `fde-t11` spec の R1 と assumption A1・A2。
//! 実装者とは別の独立したテスト作者が書く（CLAUDE.md §2(a)）。実装側がこの契約に合わせる。
//! テストを通すためにこのファイルを緩めない。
//!
//! 読み方:
//!   - 「後片付け」は、fde が戻った時点で、ホスト全体の走査（Linux は /proc/*/cmdline、
//!     macOS は ps）で、argv0 が目印（`fde-t11-<固有>`）のプロセスが 0 件、で観測する。
//!     PID 名前空間の内側の PID は使わない。
//!   - 目印の走査が本当に見つけることは対照テスト（`control_*`）で確かめる
//!     （smoke でない通常の要件では目印のプロセスが残る。対照は最後にそれを kill する）。
//!   - 裏プロセスは `bash -c 'exec -a <目印> sleep 1000'`。/bin/sh は dash で `exec -a` が無いため
//!     （spec の例は `sh -c` だが、dash では動かない）。
//!   - 時間の assert は `Instant` で測り、15 秒の上限（実装は数秒で戻るはず）。fde が 60 秒戻らなければ
//!     テスト側が fde を kill して失敗にする。
//!   - OS 別: Linux 専用は `ignore = "Linux only"`、macOS 専用は `ignore = "macOS only"`。
//!   - RED と GREEN は同じ CMD 文字列（flag ファイル（target の外）の有無で終了コードが変わる）。
//!
//! このファイルが固定した細部（仕様が沈黙している箇所。変えるなら実装と同時に）:
//!   - begin が不正な `timeout_secs` で exit 2 になるとき、stderr に `timeout_secs` が出る
//!     （clap の usage エラーによる 2 を根拠にしない）。
//!   - 上限超過のとき stderr に `timeout` が出る（人間が原因を読める）。

mod common;
mod t11_support;

use std::fs;
use std::time::Duration;

use common::{code, show, stderr};
use t11_support::{
    smoke_leave_plain, smoke_leave_setsid, smoke_marker_pids, smoke_spec, SmokeFx, SMOKE_QUICK,
    SMOKE_WATCHDOG,
};

const SMOKE: &str = "kind = \"smoke\"";

fn smoke_fx() -> SmokeFx {
    SmokeFx::ratified(&smoke_spec(SMOKE))
}

fn normal_fx() -> SmokeFx {
    SmokeFx::ratified(&smoke_spec(""))
}

fn assert_returned_quickly(b: &t11_support::Bounded, what: &str) {
    assert!(
        !b.timed_out,
        "{what}: fde did not return within {:?} (waited for a background process?): {}",
        SMOKE_WATCHDOG,
        show(&b.out)
    );
    assert!(
        b.elapsed < SMOKE_QUICK,
        "{what}: fde took {:?} (limit {:?}): {}",
        b.elapsed,
        SMOKE_QUICK,
        show(&b.out)
    );
}

fn assert_marker_gone(marker: &str, what: &str) {
    let pids = smoke_marker_pids(marker);
    assert!(
        pids.is_empty(),
        "{what}: {} process(es) with argv0 {marker} survived fde's return: {pids:?}",
        pids.len()
    );
}

// ---------------------------------------------------------------- 1. kind = smoke と完了

#[test]
fn smoke_spec_begins_ratifies_and_completes_only_with_red_then_green() {
    let fx = smoke_fx();
    let cmd = fx.smoke_flag_cmd("true");
    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    assert!(!red.timed_out, "red: {}", show(&red.out));
    assert_eq!(
        code(&red.out),
        Some(0),
        "smoke RED must be recorded: {}",
        show(&red.out)
    );
    assert_eq!(fx.smoke_records(), 1, "RED recorded");
    let mid = fx.run(&["report"]);
    assert_eq!(
        code(&mid),
        Some(1),
        "RED only is unresolved: {}",
        show(&mid)
    );

    fs::write(fx.smoke_flag(), "").unwrap();
    let green = fx.smoke_evidence("green", &cmd, SMOKE_WATCHDOG);
    assert_eq!(
        code(&green.out),
        Some(0),
        "smoke GREEN must be recorded: {}",
        show(&green.out)
    );
    assert_eq!(fx.smoke_records(), 2, "GREEN recorded");
    let rep = fx.run(&["report"]);
    assert_eq!(
        code(&rep),
        Some(0),
        "RED then GREEN completes a smoke requirement: {}",
        show(&rep)
    );
    let ver = fx.run(&["evidence", "verify"]);
    assert_eq!(code(&ver), Some(0), "verify agrees: {}", show(&ver));
}

#[test]
fn smoke_with_only_a_pass_is_not_complete() {
    let fx = smoke_fx();
    let p = fx.smoke_evidence("pass", "true", SMOKE_WATCHDOG);
    assert_eq!(code(&p.out), Some(0), "PASS recorded: {}", show(&p.out));
    assert_eq!(fx.smoke_records(), 1, "PASS recorded");
    let rep = fx.run(&["report"]);
    assert_eq!(
        code(&rep),
        Some(1),
        "smoke PASS only must not complete: {}",
        show(&rep)
    );
    let ver = fx.run(&["evidence", "verify"]);
    assert_eq!(code(&ver), Some(1), "verify agrees: {}", show(&ver));
}

// ---------------------------------------------------------------- 2. 後片付け（目印が 0 件）

fn leaves_marker_red_and_green(setsid: bool) {
    let fx = smoke_fx();
    let m = fx.smoke_new_marker();
    let leave = if setsid {
        smoke_leave_setsid(&m)
    } else {
        smoke_leave_plain(&m)
    };
    let cmd = fx.smoke_flag_cmd(&leave);

    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    assert_returned_quickly(&red, "RED");
    assert_eq!(
        code(&red.out),
        Some(0),
        "RED must be recorded: {}",
        show(&red.out)
    );
    assert_eq!(fx.smoke_records(), 1, "RED recorded");
    assert_marker_gone(&m, "after RED");

    fs::write(fx.smoke_flag(), "").unwrap();
    let green = fx.smoke_evidence("green", &cmd, SMOKE_WATCHDOG);
    assert_returned_quickly(&green, "GREEN");
    assert_eq!(
        code(&green.out),
        Some(0),
        "GREEN must be recorded: {}",
        show(&green.out)
    );
    assert_eq!(fx.smoke_records(), 2, "GREEN recorded");
    assert_marker_gone(&m, "after GREEN");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn linux_smoke_background_process_is_gone_after_red_and_green() {
    leaves_marker_red_and_green(false);
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn linux_smoke_setsid_escapee_is_gone_after_red_and_green() {
    leaves_marker_red_and_green(true);
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "macOS only")]
fn macos_smoke_background_process_is_gone_after_red_and_green() {
    leaves_marker_red_and_green(false);
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn linux_smoke_setsid_escapee_exit1_is_recorded_red_and_gone() {
    // spec acceptance: `setsid ... &` の後 `exit 1`。
    let fx = smoke_fx();
    let m = fx.smoke_new_marker();
    let cmd = format!("{}\nexit 1", smoke_leave_setsid(&m));
    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    assert_returned_quickly(&red, "RED");
    assert_eq!(
        code(&red.out),
        Some(0),
        "RED must be recorded: {}",
        show(&red.out)
    );
    assert_eq!(fx.smoke_records(), 1, "RED recorded");
    assert_marker_gone(&m, "after RED");
}

// ---------------------------------------------------------------- 3. 対照（走査が見つけることの確認）

fn control_leaves_marker(setsid: bool) {
    let fx = normal_fx();
    let m = fx.smoke_new_marker();
    let leave = if setsid {
        smoke_leave_setsid(&m)
    } else {
        smoke_leave_plain(&m)
    };
    let cmd = format!("{leave}\nexit 1");
    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    // 状態を問わず後片付け（Drop も kill するが、assert が落ちても残さないよう先に kill しない）。
    let found = smoke_marker_pids(&m);
    assert!(
        !red.timed_out,
        "control RED must return: {}",
        show(&red.out)
    );
    assert_eq!(
        code(&red.out),
        Some(0),
        "control RED recorded: {}",
        show(&red.out)
    );
    assert!(
        !found.is_empty(),
        "control: a non-smoke requirement must leave the marker process (the scan must find it)"
    );
    t11_support::smoke_kill_marker(&m);
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn control_normal_requirement_leaves_the_marker_process_linux() {
    control_leaves_marker(false);
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn control_normal_requirement_leaves_the_setsid_marker_process_linux() {
    control_leaves_marker(true);
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "macOS only")]
fn control_normal_requirement_leaves_the_marker_process_macos() {
    control_leaves_marker(false);
}

// ---------------------------------------------------------------- 4. 出力を握る裏プロセスで待たされない

fn stdout_holder_returns_quickly() {
    let fx = smoke_fx();
    let m = fx.smoke_new_marker();
    // リダイレクトなし: 裏のプロセスが stdout・stderr を握る。
    let cmd = format!("bash -c 'exec -a {m} sleep 1000' &\nexit 1");
    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    assert_returned_quickly(&red, "RED with a background stdout holder");
    assert_eq!(
        code(&red.out),
        Some(0),
        "RED must be recorded: {}",
        show(&red.out)
    );
    assert_eq!(fx.smoke_records(), 1, "RED recorded");
    assert_marker_gone(&m, "after RED");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn linux_smoke_background_stdout_holder_does_not_make_fde_wait() {
    stdout_holder_returns_quickly();
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "macOS only")]
fn macos_smoke_background_stdout_holder_does_not_make_fde_wait() {
    stdout_holder_returns_quickly();
}

// ---------------------------------------------------------------- 5. 上限超過は exit 2

fn timeout_is_indeterminate() {
    let fx = SmokeFx::ratified(&smoke_spec(&format!("{SMOKE}\ntimeout_secs = 1")));
    let m = fx.smoke_new_marker();
    let cmd = format!("bash -c 'exec -a {m} sleep 30'");
    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    assert_returned_quickly(&red, "timeout_secs = 1 with sleep 30");
    assert_eq!(
        code(&red.out),
        Some(2),
        "over the limit is exit 2: {}",
        show(&red.out)
    );
    assert!(
        stderr(&red.out).contains("timeout"),
        "stderr must name the timeout: {}",
        show(&red.out)
    );
    assert_eq!(fx.smoke_records(), 0, "nothing is recorded on exit 2");
    assert_marker_gone(&m, "after the timeout");
}

#[test]
#[cfg_attr(not(target_os = "linux"), ignore = "Linux only")]
fn linux_smoke_timeout_secs_1_with_sleep_30_is_exit_2_unrecorded_and_gone() {
    timeout_is_indeterminate();
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "macOS only")]
fn macos_smoke_timeout_secs_1_with_sleep_30_is_exit_2_unrecorded_and_gone() {
    timeout_is_indeterminate();
}

#[test]
fn smoke_without_timeout_secs_records_a_short_cmd_normally() {
    // 既定は 120 秒。120 秒より短い CMD（ここでは 2 秒）は通常どおり記録される。
    let fx = smoke_fx();
    let red = fx.smoke_evidence("red", "sleep 2\nexit 1", SMOKE_WATCHDOG);
    assert!(!red.timed_out, "{}", show(&red.out));
    assert_eq!(code(&red.out), Some(0), "recorded: {}", show(&red.out));
    assert_eq!(fx.smoke_records(), 1, "RED recorded");
}

// ---------------------------------------------------------------- 6. 不正な timeout_secs は begin が exit 2

fn assert_begin_rejects(extra: &str, what: &str) {
    let fx = SmokeFx::unregistered(&smoke_spec(extra));
    let out = fx.begin();
    assert_eq!(
        code(&out),
        Some(2),
        "{what}: begin must exit 2: {}",
        show(&out)
    );
    assert!(
        stderr(&out).contains("timeout_secs"),
        "{what}: stderr must name timeout_secs (not a usage error): {}",
        show(&out)
    );
    let st = fx.run(&["status"]);
    assert_ne!(
        code(&st),
        Some(0),
        "{what}: nothing must be registered: {}",
        show(&st)
    );
}

#[test]
fn begin_rejects_timeout_secs_zero() {
    assert_begin_rejects(&format!("{SMOKE}\ntimeout_secs = 0"), "timeout_secs = 0");
}

#[test]
fn begin_rejects_timeout_secs_3601() {
    assert_begin_rejects(
        &format!("{SMOKE}\ntimeout_secs = 3601"),
        "timeout_secs = 3601",
    );
}

#[test]
fn begin_rejects_timeout_secs_string() {
    assert_begin_rejects(
        &format!("{SMOKE}\ntimeout_secs = \"x\""),
        "timeout_secs = \"x\"",
    );
}

#[test]
fn begin_rejects_timeout_secs_float() {
    assert_begin_rejects(
        &format!("{SMOKE}\ntimeout_secs = 1.5"),
        "timeout_secs = 1.5",
    );
}

#[test]
fn begin_rejects_timeout_secs_on_a_non_smoke_requirement() {
    assert_begin_rejects("timeout_secs = 10", "timeout_secs without kind");
}

#[test]
fn begin_rejects_timeout_secs_on_a_guard_requirement() {
    assert_begin_rejects(
        "kind = \"guard\"\ntimeout_secs = 10",
        "timeout_secs on kind = guard",
    );
}

#[test]
fn control_begin_accepts_the_boundary_timeout_secs_values() {
    for n in [1, 3600, 120] {
        let fx = SmokeFx::unregistered(&smoke_spec(&format!("{SMOKE}\ntimeout_secs = {n}")));
        let out = fx.begin();
        assert_eq!(
            code(&out),
            Some(0),
            "timeout_secs = {n} is valid: {}",
            show(&out)
        );
    }
}

#[test]
fn control_begin_rejects_an_unknown_kind() {
    let fx = SmokeFx::unregistered(&smoke_spec("kind = \"launch\""));
    let out = fx.begin();
    assert_eq!(
        code(&out),
        Some(2),
        "an unknown kind stays indeterminate: {}",
        show(&out)
    );
}

// ---------------------------------------------------------------- 7. 通常の要件は変わらない

#[test]
fn control_normal_requirement_red_is_recorded_as_before() {
    let fx = normal_fx();
    let red = fx.smoke_evidence("red", "exit 1", Duration::from_secs(60));
    assert!(!red.timed_out, "{}", show(&red.out));
    assert_eq!(code(&red.out), Some(0), "{}", show(&red.out));
    assert_eq!(fx.smoke_records(), 1);
}

#[test]
fn control_normal_requirement_red_then_green_with_one_flag_cmd_completes() {
    // fixture の検証: 同じ CMD 文字列（flag の有無で終了コードが変わる）で RED→GREEN になる。
    let fx = normal_fx();
    let cmd = fx.smoke_flag_cmd("true");
    let red = fx.smoke_evidence("red", &cmd, SMOKE_WATCHDOG);
    assert_eq!(code(&red.out), Some(0), "{}", show(&red.out));
    fs::write(fx.smoke_flag(), "").unwrap();
    let green = fx.smoke_evidence("green", &cmd, SMOKE_WATCHDOG);
    assert_eq!(code(&green.out), Some(0), "{}", show(&green.out));
    let rep = fx.run(&["report"]);
    assert_eq!(code(&rep), Some(0), "{}", show(&rep));
}
