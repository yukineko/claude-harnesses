//! 負荷サンプルと subagent 同時起動上限（スタブ。実装者が置き換える）。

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

/// PSI ファイル本文から `some` 行の `avg10` を取り出す。パース不能・空は `None`。
/// （スタブ: 常に None）
#[must_use]
pub fn parse_psi_some_avg10(_text: &str) -> Option<f64> {
    None
}

/// `/proc/meminfo` 本文から `MemAvailable` (KiB) を取り出す。無い・パース不能は `None`。
/// （スタブ: 常に None）
#[must_use]
pub fn parse_mem_available_kib(_text: &str) -> Option<u64> {
    None
}

/// `proc_root`（実機では `/proc`）配下の `pressure/{cpu,memory,io}` と `meminfo` を読む。
/// 読めない項目は `None`。`cores` は呼び出し側が渡す（テストで固定するため）。
/// （スタブ: 全項目 None）
#[must_use]
pub fn sample_from_proc(_proc_root: &Path, cores: Option<u32>) -> LoadSample {
    LoadSample {
        cpu_some_avg10: None,
        memory_some_avg10: None,
        io_some_avg10: None,
        mem_available_kib: None,
        cores,
    }
}

/// 負荷から subagent 新規起動の同時上限を決める純関数。常に >= 1。
/// 測れない項目が 1 つでもあれば 1。（スタブ: 0 を返す = 契約違反）
#[must_use]
pub fn admission_limit(_sample: &LoadSample) -> u32 {
    0
}
