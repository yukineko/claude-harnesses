//! rustc を build 用 cgroup scope（`systemd-run --user --scope`）に入れる計画 (pg-w2)。
//!
//! 判定は 3 状態: scope を使う（[`ScopePlan::Scope`]）/ 使わない宣言（[`ScopePlan::Off`]）/
//! scope を作れない縮退（[`ScopePlan::Degraded`]）。縮退は「制限なし並列」ではなく、呼び出し側が
//! 同時 rustc 数を 1 に絞って scope なしで走らせるための印である（判定不能は制限側）。
//!
//! scope を作れないこと（systemd-run が無い・exec できない・`--user` の bus に繋がらない）と
//! rustc 自身の失敗は、本起動の **前** に `systemd-run --user --scope --quiet -- true` で
//! probe して分ける。probe が通った後の本起動の非 0 は rustc の終了コードとして透過する。

use crate::cgroup;
use harness_core::boundary;
use harness_core::verdict::Determination;
use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

/// build 用 scope を載せる slice 名。
pub const BUILD_SLICE: &str = "parallelguard-build.slice";
/// probe 成功をキャッシュする秒数。
pub const PROBE_TTL_SECS: u64 = 60;
/// probe 自身の待ち上限。
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
/// probe キャッシュのファイル名（state dir 直下）。
pub const PROBE_CACHE_FILE: &str = "systemd-run-probe";

/// rustc の起動方法。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopePlan {
    /// `PARALLELGUARD_SYSTEMD_RUN=off`: scope を使わず直接起動する（縮退ではない）。
    Off,
    /// scope に入れて起動する。`prefix` は rustc の前に置く argv（systemd-run 本体を含む）。
    Scope { prefix: Vec<OsString> },
    /// scope を使えない。理由つき。呼び出し側は limit=1 に縮退する。
    Degraded { reason: String },
}

/// `systemd-run` 本体の argv 接頭辞（`--` まで）。
#[must_use]
pub fn scope_prefix(systemd_run: &str, memory_high_bytes: u64) -> Vec<OsString> {
    [
        systemd_run.to_owned(),
        "--user".into(),
        "--scope".into(),
        "--quiet".into(),
        format!("--slice={BUILD_SLICE}"),
        "-p".into(),
        format!("MemoryHigh={memory_high_bytes}"),
        "--".into(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect()
}

/// `MemTotal`（KiB）。`<proc_root>/meminfo` を読み、**ファイルが無いときだけ**実機の `/proc/meminfo`
/// に当たる（MemTotal はマシンの属性で、`proc_root` は wrapper 走査用の差し替え口だから。meminfo を
/// 置かない走査専用の fake root でも scope の MemoryHigh は実機の値で決まる）。
/// 読めない・MemTotal 行が無い・解析不能は `Undetermined`（呼び出し側は縮退する）。
pub fn mem_total_kib(proc_root: &Path) -> Determination<u64> {
    let text = match boundary::read_to_string(&proc_root.join("meminfo")) {
        Determination::Known(Some(t)) => t,
        Determination::Known(None) => match boundary::read_to_string(Path::new("/proc/meminfo")) {
            Determination::Known(Some(t)) => t,
            Determination::Known(None) => {
                return Determination::undetermined("/proc/meminfo が無い");
            }
            Determination::Undetermined(u) => {
                return Determination::undetermined(u.reason().as_str().to_owned());
            }
        },
        Determination::Undetermined(u) => {
            return Determination::undetermined(u.reason().as_str().to_owned());
        }
    };
    text.lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|n| n.parse().ok())
        .map_or_else(
            || Determination::undetermined("meminfo の MemTotal を解析できない"),
            Determination::known,
        )
}

/// probe キャッシュの中身（`ok <epoch秒> <key>`）が `now` 時点で有効か。`systemd_run` には
/// [`probe_cache_key`] の key（systemd-run パス＋呼び出し元の bus 環境）を渡す。
/// 壊れている・未来の時刻・期限切れ・別 key は無効（= probe し直す）。
#[must_use]
pub fn cache_is_fresh(content: &str, systemd_run: &str, now: u64) -> bool {
    let mut it = content.trim_end().splitn(3, ' ');
    let (Some("ok"), Some(at), Some(path)) = (it.next(), it.next(), it.next()) else {
        return false;
    };
    let Ok(at) = at.parse::<u64>() else {
        return false;
    };
    path == systemd_run && at <= now && now - at < PROBE_TTL_SECS
}

/// The probe-cache key for `systemd_run` in this process's bus environment: the path, then
/// `XDG_RUNTIME_DIR` and `DBUS_SESSION_BUS_ADDRESS` (an unset or non-UTF-8 variable reads as
/// empty), tab-separated. A newline in a value would break the one-line cache format, so it is
/// replaced; the key only has to differ when the environment differs.
fn probe_cache_key(systemd_run: &str) -> String {
    let var = |k: &str| std::env::var(k).unwrap_or_default().replace('\n', " ");
    format!(
        "{systemd_run}\t{}\t{}",
        var("XDG_RUNTIME_DIR"),
        var("DBUS_SESSION_BUS_ADDRESS")
    )
}

fn probe_once(systemd_run: &str) -> Result<(), String> {
    let mut cmd = Command::new(systemd_run);
    cmd.args(["--user", "--scope", "--quiet", "--", "true"]);
    match boundary::run_with_timeout(&mut cmd, PROBE_TIMEOUT) {
        Determination::Known(out) if out.code() == 0 => Ok(()),
        Determination::Known(out) => Err(format!(
            "probe が終了コード {} で失敗: {}",
            out.code(),
            out.stderr().trim()
        )),
        Determination::Undetermined(u) => Err(u.reason().as_str().to_owned()),
    }
}

/// `$PARALLELGUARD_SYSTEMD_RUN`（`systemd_run_env`）と meminfo から [`ScopePlan`] を決める。
/// `state_dir` は probe 成功キャッシュ置き場（読めない・書けないときは毎回 probe する）。
#[must_use]
pub fn plan(
    systemd_run_env: Option<&str>,
    proc_root: &Path,
    state_dir: &Path,
    now: u64,
) -> ScopePlan {
    let sr = systemd_run_env
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("systemd-run");
    if sr == "off" {
        return ScopePlan::Off;
    }
    let total = match mem_total_kib(proc_root) {
        Determination::Known(k) => Some(k),
        Determination::Undetermined(u) => {
            return ScopePlan::Degraded {
                reason: format!(
                    "systemd-run の MemoryHigh を決める MemTotal を読めない: {}",
                    u.reason().as_str()
                ),
            };
        }
    };
    let Some(high) = cgroup::memory_high_bytes(total) else {
        return ScopePlan::Degraded {
            reason: "MemTotal が 0 で MemoryHigh を決められない".to_owned(),
        };
    };
    let cache = state_dir.join(PROBE_CACHE_FILE);
    // backlog 23fe5c72: `systemd-run --user` succeeds only for a caller that can reach the
    // user bus, so a probe result is valid only for the same bus environment. The key is the
    // systemd-run path plus the caller's XDG_RUNTIME_DIR / DBUS_SESSION_BUS_ADDRESS (unset and
    // empty read alike); a caller with a different bus environment re-probes.
    let key = probe_cache_key(sr);
    if let Determination::Known(Some(c)) = boundary::read_to_string(&cache) {
        if cache_is_fresh(&c, &key, now) {
            return ScopePlan::Scope {
                prefix: scope_prefix(sr, high),
            };
        }
    }
    match probe_once(sr) {
        Ok(()) => {
            // キャッシュは probe を省くだけの最適化。書けなければ次回また probe するだけ。
            if std::fs::create_dir_all(state_dir).is_ok() {
                let _ = std::fs::write(&cache, format!("ok {now} {key}\n"));
            }
            ScopePlan::Scope {
                prefix: scope_prefix(sr, high),
            }
        }
        Err(why) => ScopePlan::Degraded {
            reason: format!("{sr} で scope を作れない: {why}"),
        },
    }
}
