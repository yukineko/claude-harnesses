//! pgconfig R2: 毎回の hook 呼び出しと monitor の毎 tick で config を再読込する
//! （独立テスト作成者が書いた。実装者の自己検証ではない）。
//!
//! # 実装者が合わせる契約
//! - gate: 呼び出しごとに PARALLELGUARD_CONFIG を読み直す（プロセスは毎回別、キャッシュ禁止）。
//! - `monitor::Monitor::tick` は毎 tick の先頭で PARALLELGUARD_CONFIG（無ければ
//!   `$HOME/.parallelguard/config.toml`）を読み直し、実効 trigger_io / calm_below / consecutive を
//!   `DiskTracker::observe_with` に渡す。Monitor の再起動・再構築は不要。
//!   monitor テストはプロセス env を触るので、このファイルでは Monitor テストを 1 本だけ置く。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod pgconfig_common;
use pgconfig_common::*;

use parallelguard::monitor::{Actuator, DiskEvent, Monitor, MonitorConfig, Stopped, TickReport};
use std::io;
use std::path::{Path, PathBuf};

#[test]
fn gate_picks_up_config_change_between_two_real_launches() {
    let fx = Fx::new();
    fx.proc(50.0, 0.0, 0.0, 8 * KIB_PER_GIB);
    // 1 回目: config 無し -> allow。
    assert!(is_allow(&fx.gate()), "first run (no config) must allow");
    // config を書き換える（バイナリも state も同じ。何も再起動しない）。
    fx.write_cfg("psi_deny_at = 40\n");
    let o = fx.gate();
    assert!(deny_reason(&o).is_some(), "second run must deny: {o:?}");
    // 戻すと再び allow（読み直しが双方向であること）。
    fx.write_cfg("psi_deny_at = 70\n");
    assert!(is_allow(&fx.gate()), "third run must allow again");
}

// ------------------------------------------------------------ monitor 2 tick

struct Nop;
impl Actuator for Nop {
    fn stop(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(())
    }
    fn resume(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(())
    }
}

fn put_psi(root: &Path, cpu: f64, mem: f64, io: f64) {
    let d = root.join("pressure");
    std::fs::create_dir_all(&d).unwrap();
    for (n, v) in [("cpu", cpu), ("memory", mem), ("io", io)] {
        std::fs::write(d.join(n), psi_text(v)).unwrap();
    }
}

fn put_pid(root: &Path, pid: u32, comm: &str, start: u64, io_bytes: u64) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("stat"),
        format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"),
    )
    .unwrap();
    std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
    std::fs::write(
        d.join("io"),
        format!("rchar: 0\nwchar: 0\nsyscr: 0\nsyscw: 0\nread_bytes: {io_bytes}\nwrite_bytes: 0\ncancelled_write_bytes: 0\n"),
    )
    .unwrap();
}

fn monitor_cfg(base: &Path) -> MonitorConfig {
    MonitorConfig {
        proc_root: base.join("proc"),
        build_root: base.join("build"),
        state_dir: base.join("state"),
        note_dir: base.join("notes"),
        self_pid: 4_000_009,
        max_pid_targets: 3,
        max_stop_secs: 600,
        cooldown_secs: 300,
        sessions_dir: base.join("proc").join("no-sessions"),
        escalation: parallelguard::escalation::EscalationPolicy {
            high_at: 90.0,
            sustained_secs: 120,
            min_samples: 6,
        },
        term_grace_secs: 10,
    }
}

fn tick(m: &mut Monitor, base: &Path, now: u64, n: u64) -> TickReport {
    let proc = base.join("proc");
    // 同じ IO PSI サンプル（50）を毎 tick 書く。
    put_psi(&proc, 5.0, 5.0, 50.0);
    std::fs::write(
        proc.join("vmstat"),
        "nr_free_pages 1\npswpin 100\npswpout 100\n",
    )
    .unwrap();
    put_pid(&proc, 4_000_100, "cargo", 777, n * 1_000_000);
    put_pid(&proc, 4_000_009, "parallelguard", 999, n * 9_000_000);
    m.tick(now, &mut Nop)
}

#[test]
fn monitor_second_tick_uses_lowered_trigger_io_without_restart() {
    let tmp = tempfile::tempdir().unwrap();
    let base: PathBuf = tmp.path().to_path_buf();
    for d in ["proc", "build", "state", "notes", "cfgdir"] {
        std::fs::create_dir_all(base.join(d)).unwrap();
    }
    let cfg_path = base.join("cfgdir").join("config.toml");
    std::env::set_var("PARALLELGUARD_CONFIG", &cfg_path);
    std::env::set_var("HOME", base.join("home"));

    let mut m = Monitor::start(monitor_cfg(&base)).unwrap();
    // tick 1: config 無し（既定 trigger_io=60, consecutive=3）。io 50 は発火しない。
    let r1 = tick(&mut m, &base, 1, 1);
    assert_eq!(r1.disk_event, DiskEvent::None, "tick 1 with defaults");
    // tick 間で config を書き換える（trigger_io=40, consecutive=1）。Monitor は作り直さない。
    std::fs::write(&cfg_path, "trigger_io = 40\nconsecutive = 1\n").unwrap();
    // tick 2: 同じ IO PSI サンプル 50 > 40 -> 新しい閾値で即発火。
    let r2 = tick(&mut m, &base, 2, 2);
    assert_eq!(
        r2.disk_event,
        DiskEvent::Trigger,
        "tick 2 must use the lowered trigger_io: {r2:?}"
    );
}
