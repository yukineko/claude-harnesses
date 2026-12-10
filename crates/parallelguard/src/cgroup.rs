//! build 用 cgroup v2 scope の制御（スタブ。実装者が置き換える）。
//!
//! 実機では `systemd-run --user --scope` で作った scope を想定するが、この module は
//! scope のディレクトリ（`scope_dir`）を引数で受けるだけで、systemd には触れない。

use std::io;
use std::path::{Path, PathBuf};

/// freeze / thaw のヒステリシス帯。`thaw_below < freeze_at`。値は呼び出し側が決める
/// （この crate は閾値を発明しない）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FreezeBand {
    pub freeze_at: f64,
    pub thaw_below: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FreezeAction {
    Freeze,
    Thaw,
    Hold,
}

/// PSI 1 サンプルと現在の凍結状態から次の動作を決める純関数。`pressure == None`（測れない）は
/// 制限側 = `Freeze`。（スタブ: 常に Hold）
#[must_use]
pub fn decide_freeze(_pressure: Option<f64>, _frozen: bool, _band: &FreezeBand) -> FreezeAction {
    FreezeAction::Hold
}

/// scope に設定する `memory.high`（バイト）。`Some(v)` なら `0 < v <= total`。
/// 合計メモリが測れない・0 のときは `None`（= 設定してはいけない）。（スタブ: 常に None）
#[must_use]
pub fn memory_high_bytes(_mem_total_kib: Option<u64>) -> Option<u64> {
    None
}

/// `scope_dir/memory.high` に書く。ファイルが既に存在しなければ **Err**（作らない）。
///
/// # Errors
/// 書けない・無いとき。（スタブ: 何もせず Ok = 契約違反）
pub fn write_memory_high(_scope_dir: &Path, _bytes: u64) -> io::Result<()> {
    Ok(())
}

/// `scope_dir/cgroup.freeze` に `1` / `0` を書く。ファイルが無ければ **Err**（作らない）。
///
/// # Errors
/// 書けない・無いとき。（スタブ: 何もせず Ok = 契約違反）
pub fn set_freeze(_scope_dir: &Path, _frozen: bool) -> io::Result<()> {
    Ok(())
}

/// `cgroup.freeze` を読む。読めない・`0`/`1` 以外は Err（false に潰さない）。
///
/// # Errors
/// 判定不能のとき。（スタブ: 常に Ok(false)）
pub fn is_frozen(_scope_dir: &Path) -> io::Result<bool> {
    Ok(false)
}

/// 1 ステップ: `decide_freeze` して、必要なら `set_freeze` で書き、実施した動作を返す。
/// 書き込みが失敗したら **Err**（「制御できた」と返さない）。
///
/// # Errors
/// 状態の読み取り・書き込みが失敗したとき。（スタブ: 何もせず Ok(Hold)）
pub fn control_step(
    _scope_dir: &Path,
    _pressure: Option<f64>,
    _band: &FreezeBand,
) -> io::Result<FreezeAction> {
    Ok(FreezeAction::Hold)
}

/// `cgroup_root` 直下の子ディレクトリのうち `cgroup.freeze == 1` のもの（観測用）。
///
/// # Errors
/// root が読めないとき（空 Vec に潰さない）。（スタブ: 常に空）
pub fn frozen_scopes(_cgroup_root: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(Vec::new())
}
