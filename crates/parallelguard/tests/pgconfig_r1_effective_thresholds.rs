//! pgconfig R1: 9 閾値を config ファイルから設定でき、gate / admission_limit / is_low_load /
//! monitor が実効値を使う（独立テスト作成者が書いた。実装者の自己検証ではない）。
//!
//! # 実装者が合わせる公開 API（契約）
//! - `parallelguard::config::Thresholds`（Debug/Clone/PartialEq）。pub フィールドは 9 つ:
//!   `psi_deny_at: f64`, `mem_available_min_kib: u64`, `cores_per_agent: u32`,
//!   `kib_per_agent: u64`, `low_load_psi_below: f64`, `low_load_mem_available_min_kib: u64`,
//!   `trigger_io: f64`, `calm_below: f64`, `consecutive: u32`。
//!   `Thresholds::default()` は現行定数（60.0, 1048576, 4, 2097152, 20.0, 4194304, 60.0, 20.0, 3）。
//! - `parallelguard::load::admission_limit_with(&LoadSample, &Thresholds) -> u32` と
//!   `parallelguard::load::is_low_load_with(&LoadSample, &Thresholds) -> bool`。
//!   既存の `admission_limit(sample)` / `is_low_load(sample)` は既定値版として残る。
//! - `parallelguard::monitor::DiskTracker::observe_with(&PsiTriple, &Thresholds) -> DiskEvent`
//!   （trigger_io / calm_below / consecutive を実効値で使う）。既存の `observe` は既定値版。
//! - gate / status の実バイナリは PARALLELGUARD_CONFIG（絶対パス）の TOML（平坦キー）を読む。
//! - status は `subagent admission limit: N` を実効値の式で出す（低負荷は従来どおり「上限なし（低負荷）」）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod pgconfig_common;
use pgconfig_common::*;

use parallelguard::config::Thresholds;
use parallelguard::load::{admission_limit_with, is_low_load_with, LoadSample};
use parallelguard::monitor::{DiskEvent, DiskTracker, PsiTriple};

fn sample(cpu: f64, mem: f64, io: f64, avail_kib: u64, cores: u32) -> LoadSample {
    LoadSample {
        cpu_some_avg10: Some(cpu),
        memory_some_avg10: Some(mem),
        io_some_avg10: Some(io),
        mem_available_kib: Some(avail_kib),
        cores: Some(cores),
    }
}

// ------------------------------------------------------------ gate (実バイナリ)

#[test]
fn gate_psi_deny_at_from_config_denies_50_but_default_allows() {
    let fx = Fx::new();
    fx.proc(50.0, 0.0, 0.0, 8 * KIB_PER_GIB);
    // config 無し: 50 < 60 で allow。
    assert!(is_allow(&fx.gate()), "no config must allow PSI 50");
    // psi_deny_at = 40 なら deny。
    fx.write_cfg("psi_deny_at = 40\n");
    let o = fx.gate();
    let reason = deny_reason(&o).unwrap_or_else(|| panic!("expected deny: {o:?}"));
    // deny 文言に実効閾値 40 が出る（定数 60 ではない）。
    assert!(
        reason.contains("40"),
        "reason must show effective 40: {reason}"
    );
    assert!(
        !reason.contains("60"),
        "reason must not show constant 60: {reason}"
    );
}

#[test]
fn gate_mem_available_min_from_config_denies_1_5gib_but_default_allows() {
    let fx = Fx::new();
    fx.proc(0.0, 0.0, 0.0, 1_572_864); // 1.5 GiB
    assert!(
        is_allow(&fx.gate()),
        "no config must allow 1.5GiB (>= 1GiB)"
    );
    fx.write_cfg("mem_available_min_kib = 2097152\n");
    let o = fx.gate();
    let reason = deny_reason(&o).unwrap_or_else(|| panic!("expected deny: {o:?}"));
    assert!(
        reason.contains("2097152"),
        "reason must show effective 2097152: {reason}"
    );
}

// ------------------------------------------------------------ admission_limit (lib)

fn expected_limit(s: &LoadSample, t: &Thresholds) -> u32 {
    let psi = [s.cpu_some_avg10, s.memory_some_avg10, s.io_some_avg10]
        .iter()
        .map(|v| v.unwrap())
        .fold(0.0_f64, f64::max);
    let by_cores = u64::from(s.cores.unwrap() / t.cores_per_agent);
    let by_mem = s.mem_available_kib.unwrap() / t.kib_per_agent;
    let cap = by_cores.min(by_mem) as f64;
    let v = (cap * (1.0 - psi / 100.0)).floor();
    (v as u64).max(1) as u32
}

#[test]
fn admission_limit_with_matches_formula_and_is_never_below_one() {
    let mut t = Thresholds::default();
    t.cores_per_agent = 2;
    t.kib_per_agent = 1_048_576;
    // 低負荷にならないよう low_load の MemAvailable 条件を最大（64GiB）にしておく。
    t.low_load_mem_available_min_kib = 67_108_864;
    for cores in [2u32, 3, 8, 16, 64] {
        for avail in [1_048_576u64, 3_145_728, 8_388_608, 20_971_520] {
            for psi in [0.0, 10.0, 33.0, 59.0, 95.0] {
                let s = sample(psi, 0.0, 0.0, avail, cores);
                assert!(!is_low_load_with(&s, &t), "setup must be non-low-load");
                let got = admission_limit_with(&s, &t);
                assert_eq!(
                    got,
                    expected_limit(&s, &t),
                    "cores={cores} avail={avail} psi={psi}"
                );
                assert!(got >= 1);
            }
        }
    }
    // 設定値の式と既定値の式は実際に違う（テストが何も見ていないことを避ける）。
    let s = sample(10.0, 0.0, 0.0, 3_145_728, 16);
    assert_eq!(admission_limit_with(&s, &t), 2);
    let mut d = Thresholds::default();
    d.low_load_mem_available_min_kib = 67_108_864;
    assert_eq!(admission_limit_with(&s, &d), 1);
}

#[test]
fn is_low_load_with_uses_configured_psi_and_mem_thresholds() {
    let mut t = Thresholds::default();
    let s = sample(10.0, 0.0, 0.0, 8 * KIB_PER_GIB, 16);
    assert!(
        is_low_load_with(&s, &t),
        "default: PSI 10 < 20, 8GiB >= 4GiB"
    );
    t.low_load_psi_below = 5.0;
    assert!(!is_low_load_with(&s, &t), "PSI 10 >= 5 is not low load");
    t.low_load_psi_below = 20.0;
    t.low_load_mem_available_min_kib = 16 * KIB_PER_GIB;
    assert!(!is_low_load_with(&s, &t), "8GiB < 16GiB is not low load");
    // 境界: PSI ちょうど = low_load_psi_below は低負荷でない / mem ちょうどは低負荷。
    t.low_load_mem_available_min_kib = 8 * KIB_PER_GIB;
    t.low_load_psi_below = 10.0;
    assert!(!is_low_load_with(&s, &t));
    t.low_load_psi_below = 10.01;
    assert!(is_low_load_with(&s, &t));
}

#[test]
fn default_thresholds_equal_current_constants() {
    let t = Thresholds::default();
    assert_eq!(t.psi_deny_at, 60.0);
    assert_eq!(t.mem_available_min_kib, 1_048_576);
    assert_eq!(t.cores_per_agent, 4);
    assert_eq!(t.kib_per_agent, 2_097_152);
    assert_eq!(t.low_load_psi_below, 20.0);
    assert_eq!(t.low_load_mem_available_min_kib, 4_194_304);
    assert_eq!(t.trigger_io, 60.0);
    assert_eq!(t.calm_below, 20.0);
    assert_eq!(t.consecutive, 3);
}

// ------------------------------------------------------------ admission (実バイナリ: status)

fn limit_line(o: &std::process::Output) -> String {
    out(o)
        .lines()
        .find(|l| l.contains("subagent admission limit:"))
        .unwrap_or_else(|| panic!("no admission limit line: {}", out(o)))
        .to_string()
}

#[test]
fn status_admission_limit_uses_config_cores_and_kib_per_agent() {
    let mut fx = Fx::new();
    fx.cores = "16".to_string();
    fx.proc(10.0, 0.0, 0.0, 3 * KIB_PER_GIB);
    // 既定: min(16/4, 3GiB/2GiB=1) * 0.9 = 0.9 -> 1
    assert_eq!(limit_line(&fx.status()), "subagent admission limit: 1");
    fx.write_cfg("cores_per_agent = 2\nkib_per_agent = 1048576\n");
    // min(16/2=8, 3GiB/1GiB=3) * 0.9 = 2.7 -> 2
    assert_eq!(limit_line(&fx.status()), "subagent admission limit: 2");
}

#[test]
fn status_low_load_uses_config_thresholds() {
    let mut fx = Fx::new();
    fx.cores = "16".to_string();
    fx.proc(10.0, 0.0, 0.0, 8 * KIB_PER_GIB);
    assert!(
        limit_line(&fx.status()).contains("上限なし"),
        "default is low load"
    );
    fx.write_cfg("low_load_psi_below = 5\n");
    // PSI 10 >= 5 -> 低負荷でない: min(16/4=4, 8GiB/2GiB=4)*0.9 = 3.6 -> 3
    assert_eq!(limit_line(&fx.status()), "subagent admission limit: 3");
    fx.write_cfg("low_load_mem_available_min_kib = 16777216\n");
    // 8GiB < 16GiB -> 低負荷でない: 3
    assert_eq!(limit_line(&fx.status()), "subagent admission limit: 3");
}

// ------------------------------------------------------------ monitor (DiskTracker)

fn io_only(io: f64) -> PsiTriple {
    PsiTriple {
        cpu: Some(5.0),
        memory: Some(5.0),
        io: Some(io),
    }
}

#[test]
fn disk_tracker_uses_configured_trigger_io_and_consecutive() {
    let mut t = Thresholds::default();
    // 既定: io 50 は 60 未満なので発火しない。
    let mut d = DiskTracker::new();
    for _ in 0..5 {
        assert_eq!(d.observe_with(&io_only(50.0), &t), DiskEvent::None);
    }
    // trigger_io=40, consecutive=2: 50 の連続 2 サンプルで発火。
    t.trigger_io = 40.0;
    t.consecutive = 2;
    let mut d = DiskTracker::new();
    assert_eq!(d.observe_with(&io_only(50.0), &t), DiskEvent::None);
    assert_eq!(d.observe_with(&io_only(50.0), &t), DiskEvent::Trigger);
    // 境界: io ちょうど trigger_io は熱い（>=）。
    let mut d = DiskTracker::new();
    assert_eq!(d.observe_with(&io_only(40.0), &t), DiskEvent::None);
    assert_eq!(d.observe_with(&io_only(40.0), &t), DiskEvent::Trigger);
    let mut d = DiskTracker::new();
    assert_eq!(d.observe_with(&io_only(39.99), &t), DiskEvent::None);
    assert_eq!(d.observe_with(&io_only(39.99), &t), DiskEvent::None);
}

#[test]
fn disk_tracker_uses_configured_calm_below_and_consecutive_for_resume() {
    let mut t = Thresholds::default();
    t.calm_below = 30.0;
    t.consecutive = 2;
    let mut d = DiskTracker::new_stopped();
    // io 25 < 30 が連続 2 サンプルで Resume（既定の 20 / 3 回では Resume しない）。
    assert_eq!(d.observe_with(&io_only(25.0), &t), DiskEvent::None);
    assert_eq!(d.observe_with(&io_only(25.0), &t), DiskEvent::Resume);
    let mut d = DiskTracker::new_stopped();
    for _ in 0..6 {
        assert_eq!(
            d.observe_with(&io_only(25.0), &Thresholds::default()),
            DiskEvent::None,
            "default calm_below=20: io 25 never resumes"
        );
    }
}
