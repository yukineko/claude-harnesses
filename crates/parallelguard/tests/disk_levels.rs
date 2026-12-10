//! disk governor: 段階判定・空き容量の集約（純粋部分）。
//! 閾値の数値は裁定にないので、ここでは順序関係と境界の意味だけを固定する。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod disk_common;

use std::collections::HashMap;
use std::path::PathBuf;

use disk_common::*;
use harness_core::verdict::Determination;
use parallelguard::disk::*;

fn th() -> Thresholds {
    Thresholds::new(1000, 500).unwrap()
}

#[test]
#[ignore = "RED(disk-gov): classify is a stub that always returns Ok"]
fn classify_boundaries_mean_strictly_below() {
    let k = Determination::known;
    assert_eq!(
        classify(&k(1000), &th()),
        Level::Ok,
        "free == t1 は下回っていない"
    );
    assert_eq!(classify(&k(999), &th()), Level::L1);
    assert_eq!(
        classify(&k(500), &th()),
        Level::L1,
        "free == t2 は L2 ではない"
    );
    assert_eq!(classify(&k(499), &th()), Level::L2);
    assert_eq!(classify(&k(0), &th()), Level::L2);
}

#[test]
#[ignore = "RED(disk-gov): classify is a stub that always returns Ok"]
fn classify_is_monotone_and_never_returns_l3_or_l4() {
    let mut prev = classify(&Determination::known(0), &th());
    for free in (0..3000u64).step_by(7) {
        let lv = classify(&Determination::known(free), &th());
        assert!(lv <= Level::L2, "free だけでは L3/L4 にならない: {lv:?}");
        assert!(lv <= prev, "空きが増えて段階が悪化した: free={free}");
        prev = lv;
    }
    assert_eq!(prev, Level::Ok);
}

#[test]
#[ignore = "RED(disk-gov): classify is a stub that always returns Ok"]
fn classify_undetermined_is_never_ok() {
    let lv = classify(&Determination::undetermined("df failed"), &th());
    assert!(
        lv >= Level::L1,
        "測れない空きを「足りている」と扱った: {lv:?}"
    );
}

#[test]
#[ignore = "RED(disk-gov): Thresholds::new is a stub that accepts everything"]
fn thresholds_reject_values_that_disable_or_invert_the_gate() {
    assert!(Thresholds::new(500, 1000).is_err(), "t2 > t1 は不正");
    assert!(
        Thresholds::new(1000, 1000).is_err(),
        "t2 == t1 は段階にならない"
    );
    assert!(
        Thresholds::new(1000, 0).is_err(),
        "t2 == 0 は床なし = 常に合格"
    );
    assert!(Thresholds::new(0, 0).is_err());
    assert!(Thresholds::new(1000, 500).is_ok());
}

#[test]
#[ignore = "RED(disk-gov): default_mounts is a stub returning an empty list"]
fn default_mounts_include_the_windows_side_of_the_vhdx() {
    let m = default_mounts();
    assert!(
        m.contains(&PathBuf::from("/mnt/c")),
        "WSL の実空きは C: 側。既定で監視する: {m:?}"
    );
}

#[test]
#[ignore = "RED(disk-gov): min_free is a stub returning u64::MAX"]
fn min_free_is_the_minimum_over_mounts() {
    let mut m = HashMap::new();
    m.insert(PathBuf::from("/"), Determination::known(825u64));
    m.insert(PathBuf::from("/mnt/c"), Determination::known(44u64));
    let probe = FixedProbe(m);
    let got = min_free(&[PathBuf::from("/"), PathBuf::from("/mnt/c")], &probe);
    assert_eq!(got, Determination::known(44));
}

#[test]
#[ignore = "RED(disk-gov): min_free is a stub returning u64::MAX"]
fn min_free_is_undetermined_if_any_mount_is_unreadable_or_none_given() {
    let mut m = HashMap::new();
    m.insert(PathBuf::from("/"), Determination::known(825u64));
    m.insert(
        PathBuf::from("/mnt/c"),
        Determination::undetermined("df failed"),
    );
    let probe = FixedProbe(m);
    let got = min_free(&[PathBuf::from("/"), PathBuf::from("/mnt/c")], &probe);
    assert!(
        matches!(got, Determination::Undetermined(_)),
        "1 つでも測れなければ判定不能: {got:?}"
    );
    let empty = min_free(&[], &probe);
    assert!(
        matches!(empty, Determination::Undetermined(_)),
        "空集合は「監視対象なし = 合格」ではない: {empty:?}"
    );
}

#[test]
#[ignore = "RED(disk-gov): DfProbe is a stub that always returns Undetermined"]
fn df_probe_measures_a_real_directory_and_refuses_a_missing_one() {
    let t = tempfile::TempDir::new().unwrap();
    match DfProbe.free_bytes(t.path()) {
        Determination::Known(v) => assert!(v > 0),
        other => panic!("実在ディレクトリが測れない: {other:?}"),
    }
    let missing = t.path().join("nope");
    assert!(
        matches!(DfProbe.free_bytes(&missing), Determination::Undetermined(_)),
        "存在しないマウントは判定不能であって 0 でも MAX でもない"
    );
}
