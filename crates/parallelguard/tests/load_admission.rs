//! pg-load RED: 負荷サンプル → subagent 同時起動上限（ユーザー裁定 2026-12-10）。
//!
//! 閾値の具体値は裁定に無いので固定しない。**性質**で固定する:
//! - 上限は常に >= 1（0 にならない）
//! - 測れない（ファイル無し・パース不能・空・NaN）は 1（判定不能は制限側。0 ではない）
//! - 負荷が上がる（PSI 上昇 / MemAvailable 低下）と上限は増えない（単調性）
//! - 十分空いたマシンでは 1 より大きくなりうる
//!
//! 実機の `/proc` には依存しない（fixture ディレクトリを `proc_root` に渡す）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::load::{
    admission_limit, parse_mem_available_kib, parse_psi_some_avg10, sample_from_proc, LoadSample,
};
use std::fs;
use std::path::Path;

const RED: &str = "RED(pg-load): 実装待ち";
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

fn psi_text(avg10: f64) -> String {
    format!(
        "some avg10={avg10:.2} avg60=1.00 avg300=2.00 total=12345\n\
         full avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"
    )
}

fn write_proc(root: &Path, cpu: f64, mem: f64, io: f64, avail_kib: u64) {
    fs::create_dir_all(root.join("pressure")).unwrap();
    fs::write(root.join("pressure/cpu"), psi_text(cpu)).unwrap();
    fs::write(root.join("pressure/memory"), psi_text(mem)).unwrap();
    fs::write(root.join("pressure/io"), psi_text(io)).unwrap();
    fs::write(
        root.join("meminfo"),
        format!("MemTotal:       8000000 kB\nMemFree:         100000 kB\nMemAvailable:   {avail_kib} kB\nBuffers: 1 kB\n"),
    )
    .unwrap();
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn psi_parser_reads_some_avg10() {
    let _ = RED;
    assert_eq!(parse_psi_some_avg10(&psi_text(12.5)), Some(12.5));
    // full 行だけでは some は取れない
    assert_eq!(
        parse_psi_some_avg10("full avg10=9.00 avg60=0.00 avg300=0.00 total=1\n"),
        None
    );
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn psi_parser_unparseable_is_none_not_zero() {
    for bad in [
        "",
        "\n",
        "garbage",
        "some avg10=abc avg60=1 avg300=1 total=1",
        "some avg60=1.0",
    ] {
        assert_eq!(parse_psi_some_avg10(bad), None, "{bad:?}");
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn meminfo_parser_reads_mem_available() {
    let t = "MemTotal: 8000000 kB\nMemFree: 1 kB\nMemAvailable:  2900000 kB\n";
    assert_eq!(parse_mem_available_kib(t), Some(2_900_000));
    assert_eq!(parse_mem_available_kib("MemTotal: 8000000 kB\n"), None);
    assert_eq!(parse_mem_available_kib(""), None);
    assert_eq!(parse_mem_available_kib("MemAvailable: lots kB\n"), None);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn sample_from_proc_reads_fixture_tree() {
    let d = tempfile::tempdir().unwrap();
    write_proc(d.path(), 10.0, 20.0, 30.0, 3_000_000);
    let s = sample_from_proc(d.path(), Some(12));
    assert_eq!(s.cpu_some_avg10, Some(10.0));
    assert_eq!(s.memory_some_avg10, Some(20.0));
    assert_eq!(s.io_some_avg10, Some(30.0));
    assert_eq!(s.mem_available_kib, Some(3_000_000));
    assert_eq!(s.cores, Some(12));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn sample_from_missing_proc_is_all_unmeasured_and_limit_is_one() {
    let d = tempfile::tempdir().unwrap();
    // 比較対象: 同じ API で読める fixture では測れている
    let ok = tempfile::tempdir().unwrap();
    write_proc(ok.path(), 0.0, 0.0, 0.0, 6 * GIB);
    assert!(sample_from_proc(ok.path(), Some(12))
        .cpu_some_avg10
        .is_some());

    let s = sample_from_proc(&d.path().join("no-such"), Some(12));
    assert_eq!(s.cpu_some_avg10, None);
    assert_eq!(s.memory_some_avg10, None);
    assert_eq!(s.io_some_avg10, None);
    assert_eq!(s.mem_available_kib, None);
    assert_eq!(admission_limit(&s), 1);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn limit_is_at_least_one_everywhere() {
    for cpu in [0.0, 25.0, 100.0] {
        for mem in [0.0, 50.0, 100.0] {
            for io in [0.0, 100.0] {
                for avail in [0, 1, GIB, 64 * GIB] {
                    for cores in [1, 4, 64] {
                        let l = admission_limit(&sample(cpu, mem, io, avail, cores));
                        assert!(l >= 1, "{cpu} {mem} {io} {avail} {cores} -> {l}");
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn each_unmeasured_field_forces_one_even_when_the_rest_is_idle() {
    let idle = sample(0.0, 0.0, 0.0, 64 * GIB, 64);
    assert!(
        admission_limit(&idle) > 1,
        "対照: 全部測れていて空いていれば 1 超"
    );
    let mut v = [idle.clone(), idle.clone(), idle.clone(), idle.clone(), idle];
    v[0].cpu_some_avg10 = None;
    v[1].memory_some_avg10 = None;
    v[2].io_some_avg10 = None;
    v[3].mem_available_kib = None;
    v[4].cores = None;
    for (i, s) in v.iter().enumerate() {
        assert_eq!(admission_limit(s), 1, "field #{i} 欠落");
    }
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn nan_or_negative_psi_is_unmeasured_so_one() {
    let mut s = sample(0.0, 0.0, 0.0, 64 * GIB, 64);
    assert!(admission_limit(&s) > 1, "対照");
    s.cpu_some_avg10 = Some(f64::NAN);
    assert_eq!(admission_limit(&s), 1);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn idle_big_machine_may_exceed_one_and_saturated_is_one() {
    let idle = admission_limit(&sample(0.0, 0.0, 0.0, 64 * GIB, 64));
    let hot = admission_limit(&sample(100.0, 100.0, 100.0, 0, 64));
    assert!(idle > 1, "idle={idle}");
    assert_eq!(hot, 1);
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn limit_never_increases_as_load_increases() {
    let steps = [0.0, 1.0, 5.0, 10.0, 25.0, 50.0, 75.0, 100.0];
    let base = |c, m, i| sample(c, m, i, 16 * GIB, 16);
    // 3 つの PSI を個別に上げる。他は低負荷に固定。
    for which in 0..3 {
        let mut prev = u32::MAX;
        for &p in &steps {
            let s = match which {
                0 => base(p, 0.0, 0.0),
                1 => base(0.0, p, 0.0),
                _ => base(0.0, 0.0, p),
            };
            let l = admission_limit(&s);
            assert!(l <= prev, "psi #{which} {p}: {l} > {prev}");
            prev = l;
        }
    }
    // MemAvailable を下げる
    let mut prev = u32::MAX;
    for avail in [
        32 * GIB,
        16 * GIB,
        8 * GIB,
        4 * GIB,
        2 * GIB,
        GIB,
        GIB / 4,
        0,
    ] {
        let l = admission_limit(&sample(0.0, 0.0, 0.0, avail, 16));
        assert!(l <= prev, "avail {avail}: {l} > {prev}");
        prev = l;
    }
    // 端から端で実際に下がる（定数関数では通らない）
    assert!(admission_limit(&base(0.0, 0.0, 0.0)) > admission_limit(&base(100.0, 100.0, 100.0)));
}

#[test]
#[ignore = "RED(pg-load): 実装待ち"]
fn limit_never_decreases_as_cores_increase() {
    let mut prev = 0;
    for cores in [1, 2, 4, 8, 16, 64] {
        let l = admission_limit(&sample(0.0, 0.0, 0.0, 64 * GIB, cores));
        assert!(l >= prev, "cores {cores}: {l} < {prev}");
        prev = l;
    }
}
