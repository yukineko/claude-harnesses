//! RED(pg-lowload): 負荷が低いときは subagent の同時起動上限をかけない
//! （ユーザー裁定 2026-12-10「負荷が低ければ上限無視でいい」。閾値は試行値）。
//!
//! 低負荷 = cpu / memory / io の PSI `some avg10` がすべて 20 未満、かつ
//! MemAvailable >= 4GiB（4194304 KiB）。境界: PSI 20 ちょうどは低負荷でない、
//! 4GiB ちょうどは低負荷。測れない項目が 1 つでもあれば低負荷でなく、従来どおり上限 1。
//! 低負荷でなければ従来の式（`admission_limit` の旧挙動）。
//!
//! 固定する API:
//! - `load::is_low_load(&LoadSample) -> bool`
//! - `load::admission_limit` は低負荷のとき `u32::MAX`（= 上限なし）を返す。
//! - `status` は低負荷のとき `subagent admission limit: 上限なし（低負荷）` と表示し、
//!   0 や `u32::MAX` の数値には潰さない。
//!
//! 解釈: `cores` が測れない場合も「測れない項目あり」とみなし低負荷でない（制限側。
//! `LoadSample::fully_measured` と同じ範囲）。`cores` の値そのものは低負荷判定に使わない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::ledger::{Acquire, Admit, Ledger};
use parallelguard::load::{admission_limit, is_low_load, LoadSample};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 300;
const GIB: u64 = 1024 * 1024;

fn sample(cpu: f64, mem: f64, io: f64, avail_kib: u64, cores: u32) -> LoadSample {
    LoadSample {
        cpu_some_avg10: Some(cpu),
        memory_some_avg10: Some(mem),
        io_some_avg10: Some(io),
        mem_available_kib: Some(avail_kib),
        cores: Some(cores),
    }
}

// ------------------------------------------------------------------ lib

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn low_load_has_no_limit_regardless_of_cores() {
    for cores in [1, 2, 4, 64] {
        let s = sample(0.0, 0.0, 0.0, 8 * GIB, cores);
        assert!(is_low_load(&s), "cores={cores}");
        assert_eq!(admission_limit(&s), u32::MAX, "cores={cores}");
    }
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn ledger_accepts_many_agents_under_low_load_limit() {
    let state = tempfile::tempdir().unwrap();
    let l = Ledger::new(state.path().join("subagents"));
    let limit = admission_limit(&sample(0.0, 0.0, 0.0, 8 * GIB, 4));
    assert_eq!(limit, u32::MAX);
    for i in 0..10 {
        let id = format!("t{i}");
        let sess = format!("s{i}");
        let req = Acquire {
            session_id: &sess,
            tool_name: "Agent",
            tool_use_id: &id,
            owner_pid: 0,
        };
        assert_eq!(l.acquire(&req, limit, 1000), Admit::Allow, "#{i}");
    }
    assert_eq!(l.live_count(1000).unwrap(), 10);
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn psi_boundary_20_is_not_low_load() {
    for (v, low) in [(19.99, true), (20.0, false), (20.01, false)] {
        for axis in 0..3 {
            let mut p = [0.0; 3];
            p[axis] = v;
            let s = sample(p[0], p[1], p[2], 8 * GIB, 16);
            assert_eq!(is_low_load(&s), low, "axis {axis} avg10={v}");
            if low {
                assert_eq!(admission_limit(&s), u32::MAX, "axis {axis} avg10={v}");
            } else {
                assert!(admission_limit(&s) < u32::MAX, "axis {axis} avg10={v}");
            }
        }
    }
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn mem_available_boundary_4gib_is_low_load() {
    let at = sample(0.0, 0.0, 0.0, 4 * GIB, 16);
    assert!(is_low_load(&at));
    assert_eq!(admission_limit(&at), u32::MAX);
    let below = sample(0.0, 0.0, 0.0, 4 * GIB - 1, 16);
    assert!(!is_low_load(&below));
    assert!(admission_limit(&below) < u32::MAX);
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn one_hot_axis_uses_the_old_formula() {
    // cores=16, MemAvailable=64GiB: cap = min(16/4, 64GiB/2GiB) = 4。
    // 旧式 floor(cap * (1 - psi/100))。psi 20 -> 3、psi 50 -> 2。
    for axis in 0..3 {
        for (v, want) in [(20.0, 3), (50.0, 2)] {
            let mut p = [0.0; 3];
            p[axis] = v;
            let s = sample(p[0], p[1], p[2], 64 * GIB, 16);
            assert!(!is_low_load(&s), "axis {axis} v={v}");
            assert_eq!(admission_limit(&s), want, "axis {axis} v={v}");
        }
    }
    // 4GiB 未満（PSI 0）: cap = min(4, (4GiB-1)/2GiB = 1) = 1 -> 旧式の 1。
    assert_eq!(admission_limit(&sample(0.0, 0.0, 0.0, 4 * GIB - 1, 16)), 1);
    // MemAvailable 6GiB は低負荷だが、PSI 25 を足すと旧式: cap=min(16, 3)=3 * 0.75 -> 2。
    assert_eq!(admission_limit(&sample(25.0, 0.0, 0.0, 6 * GIB, 64)), 2);
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn any_unmeasured_field_is_not_low_load_and_limit_is_one() {
    let ok = sample(0.0, 0.0, 0.0, 8 * GIB, 16);
    assert!(is_low_load(&ok), "対照: 全項目が測れた低負荷");
    let cases: [(&str, LoadSample); 5] = [
        (
            "cpu",
            LoadSample {
                cpu_some_avg10: None,
                ..ok.clone()
            },
        ),
        (
            "memory",
            LoadSample {
                memory_some_avg10: None,
                ..ok.clone()
            },
        ),
        (
            "io",
            LoadSample {
                io_some_avg10: None,
                ..ok.clone()
            },
        ),
        (
            "mem_available",
            LoadSample {
                mem_available_kib: None,
                ..ok.clone()
            },
        ),
        (
            "cores",
            LoadSample {
                cores: None,
                ..ok.clone()
            },
        ),
    ];
    for (name, s) in cases {
        assert!(!is_low_load(&s), "{name} 欠落");
        assert_eq!(admission_limit(&s), 1, "{name} 欠落");
    }
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        let s = LoadSample {
            io_some_avg10: Some(bad),
            ..ok.clone()
        };
        assert!(!is_low_load(&s), "io={bad}");
        assert_eq!(admission_limit(&s), 1, "io={bad}");
    }
    let all_none = LoadSample {
        cpu_some_avg10: None,
        memory_some_avg10: None,
        io_some_avg10: None,
        mem_available_kib: None,
        cores: None,
    };
    assert!(!is_low_load(&all_none));
    assert_eq!(admission_limit(&all_none), 1);
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn limit_is_monotone_across_the_low_load_boundary() {
    // 1 軸ずつ負荷を上げる（PSI 上昇 / MemAvailable 低下）。上限は増えない。
    let psis = [0.0, 10.0, 19.99, 20.0, 25.0, 50.0, 100.0];
    for axis in 0..3 {
        let mut prev = u32::MAX;
        for v in psis {
            let mut p = [0.0; 3];
            p[axis] = v;
            let l = admission_limit(&sample(p[0], p[1], p[2], 64 * GIB, 16));
            assert!(l <= prev, "axis {axis} psi {v}: {l} > {prev}");
            prev = l;
        }
    }
    let mut prev = u32::MAX;
    for avail in [64 * GIB, 8 * GIB, 4 * GIB, 4 * GIB - 1, 2 * GIB, GIB, 0] {
        let l = admission_limit(&sample(0.0, 0.0, 0.0, avail, 16));
        assert!(l <= prev, "avail {avail}: {l} > {prev}");
        prev = l;
    }
    // 端から端: 境界で本当に下がる（定数関数では通らない）。
    assert_eq!(
        admission_limit(&sample(19.99, 0.0, 0.0, 4 * GIB, 16)),
        u32::MAX
    );
    assert!(admission_limit(&sample(20.0, 0.0, 0.0, 4 * GIB, 16)) < u32::MAX);

    // 全軸の直積で、「より低負荷な標本の上限 >= より高負荷な標本の上限」。
    let ps = [0.0, 19.99, 20.0, 45.0];
    let ms = [8 * GIB, 4 * GIB, 4 * GIB - 1, 2 * GIB];
    let mut all = Vec::new();
    for &c in &ps {
        for &m in &ps {
            for &i in &ps {
                for &a in &ms {
                    all.push((c, m, i, a));
                }
            }
        }
    }
    for lo in &all {
        for hi in &all {
            let dominated = hi.0 >= lo.0 && hi.1 >= lo.1 && hi.2 >= lo.2 && hi.3 <= lo.3;
            if dominated {
                let l_lo = admission_limit(&sample(lo.0, lo.1, lo.2, lo.3, 16));
                let l_hi = admission_limit(&sample(hi.0, hi.1, hi.2, hi.3, 16));
                assert!(l_lo >= l_hi, "{lo:?} -> {l_lo} < {hi:?} -> {l_hi}");
            }
        }
    }
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn limit_never_decreases_as_cores_increase_under_both_regimes() {
    for (psi, avail) in [(0.0, 64 * GIB), (30.0, 64 * GIB), (0.0, 3 * GIB)] {
        let mut prev = 0;
        for cores in [1, 2, 4, 8, 16, 64] {
            let l = admission_limit(&sample(psi, 0.0, 0.0, avail, cores));
            assert!(
                l >= prev,
                "psi {psi} avail {avail} cores {cores}: {l} < {prev}"
            );
            prev = l;
        }
    }
}

// --------------------------------------------------------------- binary

fn psi(v: f64) -> String {
    format!(
        "some avg10={v:.2} avg60=0.08 avg300=0.51 total=356207756\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n"
    )
}

fn fake_proc(dir: &Path, cpu: f64, mem_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi(cpu)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi(0.0)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(0.0)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal:       16000000 kB\nMemAvailable:    {mem_kib} kB\n"),
    )
    .unwrap();
}

fn run(proc_root: &Path, state: &Path, cores: &str, sub: &str, body: &str) -> Output {
    let mut c = Command::new(BIN)
        .arg(sub)
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", cores)
        .env("PARALLELGUARD_WAIT_BUDGET_MS", BUDGET_MS.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn pre(session: &str, tool: &str, id: &str) -> String {
    serde_json::json!({
        "session_id": session, "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": id, "tool_input": {"command": "true"},
    })
    .to_string()
}

fn is_deny(o: &Output) -> bool {
    let Ok(v) =
        serde_json::from_str::<serde_json::Value>(String::from_utf8_lossy(&o.stdout).trim())
    else {
        return false;
    };
    o.status.code() == Some(0) && v["hookSpecificOutput"]["permissionDecision"] == "deny"
}

fn is_allow(o: &Output) -> bool {
    o.status.code() == Some(0) && !is_deny(o)
}

/// 別々のセッションから Agent を 10 本 gate し、allow された本数を返す（cores=4）。
fn allowed_of_ten(cpu: f64, mem_kib: u64) -> usize {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), cpu, mem_kib);
    (0..10)
        .filter(|i| {
            let o = run(
                p.path(),
                s.path(),
                "4",
                "gate",
                &pre(&format!("s{i}"), "Agent", &format!("t{i}")),
            );
            assert!(o.status.code() == Some(0), "gate が異常終了: {o:?}");
            is_allow(&o)
        })
        .count()
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn gate_allows_ten_agents_from_ten_sessions_under_low_load() {
    // cores=4 は旧式なら上限 1。低負荷（PSI 0, MemAvailable 8GiB）では 10 本とも通る。
    assert_eq!(allowed_of_ten(0.0, 8 * 1024 * 1024), 10);
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn gate_keeps_the_old_limit_when_cpu_psi_is_30() {
    // 同じ条件で cpu PSI だけ 30: 旧式 floor(min(1, 4) * 0.7) = 0 -> 下限 1。
    assert_eq!(allowed_of_ten(30.0, 8 * 1024 * 1024), 1);
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn gate_boundaries_at_binary_level() {
    assert_eq!(allowed_of_ten(19.99, 8 * 1024 * 1024), 10, "PSI 19.99");
    assert_eq!(allowed_of_ten(20.0, 8 * 1024 * 1024), 1, "PSI 20 ちょうど");
    assert_eq!(allowed_of_ten(0.0, 4 * 1024 * 1024), 10, "4GiB ちょうど");
    assert_eq!(
        allowed_of_ten(0.0, 4 * 1024 * 1024 - 1),
        1,
        "4GiB - 1 KiB: 旧式 min(1, 1) = 1"
    );
}

fn status(proc_root: &Path, cores: &str) -> String {
    let s = tempfile::tempdir().unwrap();
    let o = run(proc_root, s.path(), cores, "status", "");
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn status_says_no_limit_under_low_load_not_zero_or_huge() {
    let p = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 8 * 1024 * 1024);
    let t = status(p.path(), "16");
    assert!(
        t.contains("subagent admission limit: 上限なし（低負荷）"),
        "{t}"
    );
    assert!(!t.contains("4294967295"), "u32::MAX を数値で出さない: {t}");
    assert!(!t.contains("admission limit: 0"), "0 に潰さない: {t}");
}

#[test]
#[ignore = "RED(pg-lowload): 実装待ち"]
fn status_shows_the_number_when_not_low_load() {
    let p = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 30.0, 8 * 1024 * 1024);
    // cores=16, 8GiB: cap=min(4, 4)=4, headroom 0.7 -> floor(2.8) = 2
    let t = status(p.path(), "16");
    assert!(t.contains("subagent admission limit: 2\n"), "{t}");
    assert!(!t.contains("上限なし"), "{t}");
    // 測れない（空の fake /proc）は 1 のまま。「上限なし」にしない。
    let empty = tempfile::tempdir().unwrap();
    let t = status(empty.path(), "16");
    assert!(t.contains("subagent admission limit: 1\n"), "{t}");
    assert!(!t.contains("上限なし"), "{t}");
}
