//! pg-load RED (A): build 用 cgroup v2 scope の制御（追加裁定 2026-12-10）。
//!
//! 実機の cgroup / systemd には触れない。`scope_dir` は fixture ディレクトリ
//! （`cgroup.freeze` / `memory.high` を普通のファイルとして置く）。閾値は固定せず、帯を
//! 引数で受けて **性質** で検証する: 高で freeze・低で thaw・中間帯は現状維持（hysteresis）、
//! 測れないは freeze 側、書けないは Err（成功と報告しない）、memory.high は 0 超・総量以下。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::cgroup::{
    control_step, decide_freeze, frozen_scopes, is_frozen, memory_high_bytes, set_freeze,
    write_memory_high, FreezeAction, FreezeBand,
};
use std::fs;

const BAND: FreezeBand = FreezeBand {
    freeze_at: 40.0,
    thaw_below: 10.0,
};

fn scope(root: &std::path::Path, name: &str, freeze: &str) -> std::path::PathBuf {
    let d = root.join(name);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("cgroup.freeze"), freeze).unwrap();
    fs::write(d.join("memory.high"), "max\n").unwrap();
    d
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn high_pressure_freezes_and_low_thaws() {
    assert_eq!(
        decide_freeze(Some(BAND.freeze_at), false, &BAND),
        FreezeAction::Freeze
    );
    assert_eq!(
        decide_freeze(Some(100.0), false, &BAND),
        FreezeAction::Freeze
    );
    assert_eq!(decide_freeze(Some(0.0), true, &BAND), FreezeAction::Thaw);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn middle_band_holds_current_state_no_flapping() {
    let mid = (BAND.freeze_at + BAND.thaw_below) / 2.0;
    // 対照: 帯の外では動く
    assert_eq!(
        decide_freeze(Some(BAND.freeze_at), false, &BAND),
        FreezeAction::Freeze
    );
    // 帯の中では、凍結中なら凍結のまま・解凍中なら解凍のまま（= 何も書かない）
    assert_eq!(decide_freeze(Some(mid), true, &BAND), FreezeAction::Hold);
    assert_eq!(decide_freeze(Some(mid), false, &BAND), FreezeAction::Hold);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn unmeasured_pressure_is_restrictive() {
    assert_eq!(decide_freeze(None, false, &BAND), FreezeAction::Freeze);
    // 既に凍結中なら Thaw にはならない
    assert_ne!(decide_freeze(None, true, &BAND), FreezeAction::Thaw);
    assert_ne!(
        decide_freeze(Some(f64::NAN), true, &BAND),
        FreezeAction::Thaw
    );
    assert_eq!(
        decide_freeze(Some(f64::NAN), false, &BAND),
        FreezeAction::Freeze
    );
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn memory_high_is_positive_finite_and_within_machine_memory() {
    for total in [1u64, 1024, 8 * 1024 * 1024, 64 * 1024 * 1024] {
        let v = memory_high_bytes(Some(total)).expect("測れていれば Some");
        assert!(v > 0, "{total}");
        assert!(v <= total * 1024, "{total}: {v} がマシンのメモリ超過");
    }
    assert_eq!(memory_high_bytes(None), None);
    assert_eq!(memory_high_bytes(Some(0)), None);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn writes_go_to_the_cgroup_files() {
    let d = tempfile::tempdir().unwrap();
    let s = scope(d.path(), "build.scope", "0\n");
    set_freeze(&s, true).unwrap();
    assert_eq!(
        fs::read_to_string(s.join("cgroup.freeze")).unwrap().trim(),
        "1"
    );
    assert!(is_frozen(&s).unwrap());
    set_freeze(&s, false).unwrap();
    assert_eq!(
        fs::read_to_string(s.join("cgroup.freeze")).unwrap().trim(),
        "0"
    );
    write_memory_high(&s, 123_456).unwrap();
    assert_eq!(
        fs::read_to_string(s.join("memory.high")).unwrap().trim(),
        "123456"
    );
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn unwritable_or_missing_cgroup_files_are_errors_not_success() {
    let d = tempfile::tempdir().unwrap();
    let missing = d.path().join("no-such.scope");
    assert!(set_freeze(&missing, true).is_err());
    assert!(write_memory_high(&missing, 1).is_err());
    assert!(is_frozen(&missing).is_err());
    assert!(!missing.exists(), "存在しない scope を作らない");
    // ディレクトリはあるが cgroup.freeze が無い: 作らずに Err
    let bare = d.path().join("bare");
    fs::create_dir_all(&bare).unwrap();
    assert!(set_freeze(&bare, true).is_err());
    assert!(!bare.join("cgroup.freeze").exists());
    // 中身が 0/1 でない: 読めても false に潰さない
    let junk = scope(d.path(), "junk.scope", "banana\n");
    assert!(is_frozen(&junk).is_err());
    // 制御ステップは書けなければ Err（Freeze を返さない）
    assert!(control_step(&missing, Some(100.0), &BAND).is_err());
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn control_step_applies_and_reports_the_action() {
    let d = tempfile::tempdir().unwrap();
    let s = scope(d.path(), "build.scope", "0\n");
    assert_eq!(
        control_step(&s, Some(90.0), &BAND).unwrap(),
        FreezeAction::Freeze
    );
    assert!(is_frozen(&s).unwrap());
    let mid = (BAND.freeze_at + BAND.thaw_below) / 2.0;
    assert_eq!(
        control_step(&s, Some(mid), &BAND).unwrap(),
        FreezeAction::Hold
    );
    assert!(is_frozen(&s).unwrap(), "中間帯で解凍しない");
    assert_eq!(
        control_step(&s, Some(1.0), &BAND).unwrap(),
        FreezeAction::Thaw
    );
    assert!(!is_frozen(&s).unwrap());
    assert_eq!(
        control_step(&s, Some(mid), &BAND).unwrap(),
        FreezeAction::Hold
    );
    assert!(!is_frozen(&s).unwrap(), "中間帯で凍結しない");
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn frozen_scopes_are_observable() {
    let d = tempfile::tempdir().unwrap();
    let a = scope(d.path(), "a.scope", "1\n");
    let _b = scope(d.path(), "b.scope", "0\n");
    let c = scope(d.path(), "c.scope", "1\n");
    let mut got = frozen_scopes(d.path()).unwrap();
    got.sort();
    assert_eq!(got, vec![a, c]);
    // root が読めないのは空ではなく Err
    assert!(frozen_scopes(&d.path().join("gone")).is_err());
}
