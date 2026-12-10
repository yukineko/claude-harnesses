//! build 用 cgroup v2 scope の制御。
//!
//! 実機では `systemd-run --user --scope` で作った scope を想定するが、この module は
//! scope のディレクトリ（`scope_dir`）を引数で受けるだけで、systemd には触れない。

use harness_core::verdict::Determination;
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

/// PSI 1 サンプルと現在の凍結状態から次の動作を決める純関数。`pressure == None` / NaN
/// （測れない）は制限側: 解凍中なら `Freeze`、凍結中なら `Hold`（解凍しない）。
/// `thaw_below <= p < freeze_at` の帯では現状維持（`Hold`）してばたつきを防ぐ。
#[must_use]
pub fn decide_freeze(pressure: Option<f64>, frozen: bool, band: &FreezeBand) -> FreezeAction {
    let measured = pressure.filter(|p| !p.is_nan());
    match (measured, frozen) {
        (None, false) => FreezeAction::Freeze,
        (None, true) => FreezeAction::Hold,
        (Some(p), false) if p >= band.freeze_at => FreezeAction::Freeze,
        (Some(p), true) if p < band.thaw_below => FreezeAction::Thaw,
        (Some(_), _) => FreezeAction::Hold,
    }
}

/// scope に設定する `memory.high`（バイト）= 合計メモリの 3/4（最低 1 バイト）。
/// `Some(v)` なら `0 < v <= total`。合計メモリが測れない・0 のときは `None`（= 設定してはいけない）。
#[must_use]
pub fn memory_high_bytes(mem_total_kib: Option<u64>) -> Option<u64> {
    let total_bytes = mem_total_kib.filter(|k| *k > 0)?.saturating_mul(1024);
    Some((total_bytes / 4).saturating_mul(3).max(1))
}

/// 既存ファイルにだけ書く（作らない）。cgroup の制御ファイルは kernel が用意するもので、
/// 無いことは「その scope が無い / cgroup v2 でない」を意味する。作って成功扱いにしない。
fn write_existing(path: &Path, content: &str) -> io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .create(false)
        .open(path)?;
    f.write_all(content.as_bytes())
}

/// `scope_dir/memory.high` に書く。ファイルが既に存在しなければ **Err**（作らない）。
///
/// # Errors
/// 書けない・無いとき。
pub fn write_memory_high(scope_dir: &Path, bytes: u64) -> io::Result<()> {
    write_existing(&scope_dir.join("memory.high"), &format!("{bytes}\n"))
}

/// `scope_dir/cgroup.freeze` に `1` / `0` を書く。ファイルが無ければ **Err**（作らない）。
///
/// # Errors
/// 書けない・無いとき。
pub fn set_freeze(scope_dir: &Path, frozen: bool) -> io::Result<()> {
    write_existing(
        &scope_dir.join("cgroup.freeze"),
        if frozen { "1\n" } else { "0\n" },
    )
}

/// `scope_dir/cgroup.kill` に `1` を書く（scope 内の全プロセスを SIGKILL する）。
/// ファイルが無ければ **Err**（作らない。cgroup v2 でない / scope が無い）。
///
/// # Errors
/// 書けない・無いとき。
pub fn kill_scope(scope_dir: &Path) -> io::Result<()> {
    write_existing(&scope_dir.join("cgroup.kill"), "1\n")
}

/// `cgroup.freeze` を読む。読めない・`0`/`1` 以外は Err（false に潰さない）。
///
/// # Errors
/// 判定不能のとき。
pub fn is_frozen(scope_dir: &Path) -> io::Result<bool> {
    let path = scope_dir.join("cgroup.freeze");
    let raw = match harness_core::boundary::read_to_string(&path) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} が無い", path.display()),
            ))
        }
        Determination::Undetermined(u) => {
            return Err(io::Error::other(format!(
                "{} を読めない: {u}",
                path.display()
            )))
        }
    };
    match raw.trim() {
        "1" => Ok(true),
        "0" => Ok(false),
        other => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("cgroup.freeze の値が 0/1 でない: {other:?}"),
        )),
    }
}

/// 1 ステップ: `decide_freeze` して、必要なら `set_freeze` で書き、実施した動作を返す。
/// 書き込みが失敗したら **Err**（「制御できた」と返さない）。
///
/// # Errors
/// 状態の読み取り・書き込みが失敗したとき。
pub fn control_step(
    scope_dir: &Path,
    pressure: Option<f64>,
    band: &FreezeBand,
) -> io::Result<FreezeAction> {
    let frozen = is_frozen(scope_dir)?;
    let action = decide_freeze(pressure, frozen, band);
    match action {
        FreezeAction::Freeze => set_freeze(scope_dir, true)?,
        FreezeAction::Thaw => set_freeze(scope_dir, false)?,
        FreezeAction::Hold => {}
    }
    Ok(action)
}

/// `cgroup_root` 直下の子ディレクトリのうち `cgroup.freeze == 1` のもの（観測用）。
/// `cgroup.freeze` を持たない子は scope ではないので数えない。持っているのに読めない子は
/// Err（凍結していないことにしない）。
///
/// # Errors
/// root が読めないとき（空 Vec に潰さない）、子の凍結状態が判定不能なとき。
pub fn frozen_scopes(cgroup_root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let entries = match harness_core::boundary::read_dir_entries_checked(cgroup_root) {
        Determination::Known(Some(v)) => v,
        Determination::Known(None) => {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{} が無い", cgroup_root.display()),
            ))
        }
        Determination::Undetermined(u) => {
            return Err(io::Error::other(format!(
                "{} を列挙できない: {u}",
                cgroup_root.display()
            )))
        }
    };
    for path in entries {
        if !path.is_dir() || !path.join("cgroup.freeze").exists() {
            continue;
        }
        if is_frozen(&path)? {
            out.push(path);
        }
    }
    Ok(out)
}
