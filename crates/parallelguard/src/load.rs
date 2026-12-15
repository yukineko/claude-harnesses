//! 負荷サンプルと subagent 同時起動上限（pg-load, ユーザー裁定 2026-12-10）。
//!
//! マシン全体の負荷（PSI・MemAvailable・コア数）を測り、そこから subagent（Task/Agent）の
//! 新規起動の同時上限を **動的に** 決める。固定の本数は持たない。
//!
//! # 判定不能は制限側
//! 測れなかった項目は `None`（0 ではない）で表す。1 項目でも測れなければ上限は 1。
//! パースできない値・NaN・負値・無限大も「測れなかった」として `None` に倒す
//! （0 や満タンへ潰さない）。

use crate::config::Thresholds;
use std::path::Path;

/// マシン全体の負荷サンプル。`None` は「測れなかった」（0 ではない）。
#[derive(Debug, Clone, PartialEq)]
pub struct LoadSample {
    /// `/proc/pressure/cpu` の `some avg10`（百分率 0..=100）
    pub cpu_some_avg10: Option<f64>,
    /// `/proc/pressure/memory` の `some avg10`
    pub memory_some_avg10: Option<f64>,
    /// `/proc/pressure/io` の `some avg10`
    pub io_some_avg10: Option<f64>,
    /// `/proc/meminfo` の `MemAvailable`（KiB）
    pub mem_available_kib: Option<u64>,
    /// 論理コア数
    pub cores: Option<u32>,
}

impl LoadSample {
    /// 3 つの PSI のうち最大値。1 つでも測れない（None・非有限・負）なら `None`。
    #[must_use]
    pub fn max_psi(&self) -> Option<f64> {
        let mut m = 0.0_f64;
        for v in [
            self.cpu_some_avg10,
            self.memory_some_avg10,
            self.io_some_avg10,
        ] {
            let v = valid_psi(v)?;
            m = m.max(v);
        }
        Some(m)
    }

    /// 負荷をまったく測れなかったサンプル。下流はすべて制限側に解決する。
    #[must_use]
    pub fn unmeasured(cores: Option<u32>) -> Self {
        Self {
            cpu_some_avg10: None,
            memory_some_avg10: None,
            io_some_avg10: None,
            mem_available_kib: None,
            cores,
        }
    }

    /// 全項目が測れているか（`cores` と MemAvailable を含む）。
    #[must_use]
    pub fn fully_measured(&self) -> bool {
        self.max_psi().is_some() && self.mem_available_kib.is_some() && self.cores.is_some()
    }
}

/// PSI として有効な値（有限かつ 0 以上）だけを通す。
fn valid_psi(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite() && *x >= 0.0)
}

/// PSI ファイル本文から `some` 行の `avg10` を取り出す。パース不能・空・非有限・負は `None`。
#[must_use]
pub fn parse_psi_some_avg10(text: &str) -> Option<f64> {
    let line = text
        .lines()
        .find(|l| l.split_whitespace().next() == Some("some"))?;
    let raw = line
        .split_whitespace()
        .find_map(|t| t.strip_prefix("avg10="))?;
    valid_psi(raw.parse::<f64>().ok())
}

/// `/proc/meminfo` 本文から `MemAvailable` (KiB) を取り出す。無い・パース不能は `None`。
#[must_use]
pub fn parse_mem_available_kib(text: &str) -> Option<u64> {
    parse_meminfo_kib(text, "MemAvailable:")
}

/// `/proc/meminfo` 本文から `MemTotal` (KiB) を取り出す。無い・パース不能は `None`。
#[must_use]
pub fn parse_mem_total_kib(text: &str) -> Option<u64> {
    parse_meminfo_kib(text, "MemTotal:")
}

fn parse_meminfo_kib(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with(key))?;
    line[key.len()..].split_whitespace().next()?.parse().ok()
}

/// `proc_root`（実機では `/proc`）配下の `pressure/{cpu,memory,io}` と `meminfo` を読む。
/// 読めない項目は `None`。`cores` は呼び出し側が渡す（テストで固定するため）。
#[must_use]
pub fn sample_from_proc(proc_root: &Path, cores: Option<u32>) -> LoadSample {
    // 読めない（absent / undetermined）は None = 測れない。下流（tool_gate・admission）は
    // None を制限側に解決する。
    let read = |p: std::path::PathBuf| match harness_core::boundary::read_to_string(&p) {
        harness_core::verdict::Determination::Known(Some(t)) => Some(t),
        _ => None,
    };
    let psi = |name: &str| {
        read(proc_root.join("pressure").join(name)).and_then(|t| parse_psi_some_avg10(&t))
    };
    LoadSample {
        cpu_some_avg10: psi("cpu"),
        memory_some_avg10: psi("memory"),
        io_some_avg10: psi("io"),
        mem_available_kib: read(proc_root.join("meminfo"))
            .and_then(|t| parse_mem_available_kib(&t)),
        cores,
    }
}

/// 実機の今のサンプルを取る（[`sample_host`]）。コア数は `available_parallelism`
/// （取れなければ `None` = 測れない）。
#[must_use]
pub fn sample_now() -> LoadSample {
    let cores = std::thread::available_parallelism()
        .ok()
        .and_then(|n| u32::try_from(n.get()).ok());
    sample_host(cores)
}

/// この OS の実機の負荷: macOS は [`crate::load_macos`]、それ以外は `/proc`。
#[must_use]
pub fn sample_host(cores: Option<u32>) -> LoadSample {
    if cfg!(target_os = "macos") {
        crate::load_macos::sample(cores)
    } else {
        sample_from_proc(Path::new("/proc"), cores)
    }
}

/// subagent 1 本あたりに見込むコア数（この crate の経験的な設計値。裁定に具体値は無い）。
pub(crate) const CORES_PER_AGENT: u32 = 4;
/// subagent 1 本あたりに見込む MemAvailable（KiB）。2 GiB。
pub(crate) const KIB_PER_AGENT: u64 = 2 * 1024 * 1024;

/// 低負荷とみなす PSI `some avg10` の上限（未満）。試行値（ユーザー裁定 2026-12-10）。
pub(crate) const LOW_LOAD_PSI_BELOW: f64 = 20.0;
/// 低負荷とみなす MemAvailable の下限（KiB、以上）。4 GiB。試行値。
pub(crate) const LOW_LOAD_MEM_AVAILABLE_MIN_KIB: u64 = 4 * 1024 * 1024;

/// 低負荷か。cpu / memory / io の PSI `some avg10` がすべて 20 未満で、かつ
/// MemAvailable が 4 GiB 以上のときだけ true（ユーザー裁定 2026-12-10
/// 「負荷が低ければ上限無視でいい」、閾値は試行値）。
///
/// 測れていない項目（`cores` を含む）が 1 つでもあれば false（判定不能は制限側）。
/// `cores` の値そのものは判定に使わない。
#[must_use]
pub fn is_low_load(sample: &LoadSample) -> bool {
    is_low_load_with(sample, &Thresholds::default())
}

/// [`is_low_load`] を実効閾値（`low_load_psi_below` / `low_load_mem_available_min_kib`）で。
#[must_use]
pub fn is_low_load_with(sample: &LoadSample, t: &Thresholds) -> bool {
    sample.fully_measured()
        && sample.max_psi().is_some_and(|p| p < t.low_load_psi_below)
        && sample
            .mem_available_kib
            .is_some_and(|m| m >= t.low_load_mem_available_min_kib)
}

/// 負荷から subagent 新規起動の同時上限を決める純関数。
///
/// 低負荷（[`is_low_load`]）なら `u32::MAX`（= 上限なし）。それ以外は常に >= 1。
/// 測れない項目（None・NaN・負値）が 1 つでもあれば低負荷でなく、上限は 1（判定不能は制限側）。
/// 資源上限 `min(cores / 4, MemAvailable / 2GiB)` に、PSI の最大値から作る余裕係数
/// `1 - max_psi/100` を掛けて切り捨てる。PSI 上昇・MemAvailable 低下で増えず、
/// コア数増加で減らない（単調）。ただし低負荷への遷移では上限なしへ跳ぶ
/// （低負荷の内側と外側で単調性は成り立つが、境界をまたぐと非単調に見える点に注意）。
#[must_use]
pub fn admission_limit(sample: &LoadSample) -> u32 {
    admission_limit_with(sample, &Thresholds::default())
}

/// [`admission_limit`] を実効閾値で。`cores_per_agent` / `kib_per_agent` が 0（呼び出し側が
/// 範囲検証をしていない）なら割れないので上限 1（判定不能は制限側）。
#[must_use]
pub fn admission_limit_with(sample: &LoadSample, t: &Thresholds) -> u32 {
    if is_low_load_with(sample, t) {
        return u32::MAX;
    }
    let (Some(psi), Some(avail), Some(cores)) =
        (sample.max_psi(), sample.mem_available_kib, sample.cores)
    else {
        return 1;
    };
    let (Some(by_cores), Some(by_mem)) = (
        cores.checked_div(t.cores_per_agent).map(u64::from),
        avail.checked_div(t.kib_per_agent),
    ) else {
        return 1;
    };
    let cap = by_cores.min(by_mem);
    let headroom = (1.0 - psi.min(100.0) / 100.0).clamp(0.0, 1.0);
    // 切り捨て（cap は u32 に収まる: by_cores <= u32::MAX）。
    let scaled = (cap as f64 * headroom).floor();
    let scaled = if scaled.is_finite() && scaled >= 0.0 {
        scaled as u64
    } else {
        0
    };
    u32::try_from(scaled.max(1)).unwrap_or(1)
}
