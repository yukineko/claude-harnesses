//! macOS の負荷測定。Linux の `/proc/pressure` に当たるものが無いので、OS が公開する値から
//! [`LoadSample`] を作る（ユーザー裁定 2026-12-11: macOS でも CPU・メモリ・ディスクを実測する）。
//!
//! PSI と同じ 0..=100 の目盛りに写す。写し方は試行値:
//! - cpu: 1 分 load average と、今実行中・実行待ちのスレッド数の低いほうのうち、コア数を超えて
//!   待っている割合（load average は遅れて下がるので、空いた直後に止め続けないため）。
//! - memory: カーネルの逼迫レベル（1=normal → 0、2=warn → 50、4=critical → 100）。
//! - io: 短い間隔で 2 回読んだ累積値の差から出す、1 操作あたりの平均応答時間（1 ms = 1 点）。
//! - MemAvailable: 物理メモリ × カーネルの空き率。
//!
//! 読めない・パースできない項目は `None`（判定不能は制限側。0 に潰さない）。

use crate::load::LoadSample;
use harness_core::verdict::Determination;
use std::process::Command;
use std::time::Duration;

/// 1 回の外部コマンドの上限。超えたら測れなかった扱い。
const COMMAND_TIMEOUT: Duration = Duration::from_secs(1);
/// ディスクの累積値を 2 回読む間隔。
const DISK_WINDOW: Duration = Duration::from_millis(80);
/// これより少ない操作数の平均応答時間は、1 回の揺れで決まるので逼迫の証拠にしない。
const DISK_MIN_OPS: u64 = 8;

/// ディスクの累積値（全デバイスの合計）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiskTotals {
    /// 完了した読み書きの回数
    pub ops: u64,
    /// 読み書きにかかった時間（ナノ秒）
    pub nanos: u64,
}

/// コア数を超えて待っている割合（0..=100）。
#[must_use]
pub fn cpu_pressure(load1: f64, cores: u32) -> Option<f64> {
    if !load1.is_finite() || load1 < 0.0 || cores == 0 {
        return None;
    }
    let cores = f64::from(cores);
    Some(if load1 <= cores {
        0.0
    } else {
        (load1 - cores) / load1 * 100.0
    })
}

/// カーネルのメモリ逼迫レベル → 0..=100。知らない値は `None`。
#[must_use]
pub fn memory_pressure(level: u32) -> Option<f64> {
    match level {
        1 => Some(0.0),
        2 => Some(50.0),
        4 => Some(100.0),
        _ => None,
    }
}

/// 2 回の累積値の差から出すディスクの逼迫。累積値が減っていれば `None`。
#[must_use]
pub fn disk_pressure(before: DiskTotals, after: DiskTotals) -> Option<f64> {
    let ops = after.ops.checked_sub(before.ops)?;
    let nanos = after.nanos.checked_sub(before.nanos)?;
    if ops < DISK_MIN_OPS {
        return Some(0.0);
    }
    let millis_per_op = nanos as f64 / ops as f64 / 1_000_000.0;
    Some(millis_per_op.min(100.0))
}

/// `sysctl -n vm.loadavg kern.memorystatus_vm_pressure_level kern.memorystatus_level hw.memsize`
/// の 4 行を読んだ値。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SysctlValues {
    pub load1: f64,
    pub pressure_level: u32,
    pub mem_available_kib: u64,
}

/// 上の 4 行をパースする。1 つでも欠けていれば `None`。
#[must_use]
pub fn parse_sysctl(text: &str) -> Option<SysctlValues> {
    let mut lines = text.lines();
    let load1 = lines
        .next()?
        .trim()
        .strip_prefix('{')?
        .split_whitespace()
        .next()?
        .parse::<f64>()
        .ok()?;
    let pressure_level = lines.next()?.trim().parse::<u32>().ok()?;
    let free_percent = lines.next()?.trim().parse::<u64>().ok()?;
    let bytes = lines.next()?.trim().parse::<u64>().ok()?;
    if free_percent > 100 {
        return None;
    }
    Some(SysctlValues {
        load1,
        pressure_level,
        mem_available_kib: bytes / 1024 / 100 * free_percent,
    })
}

/// `ioreg` の `"Statistics" = {...}` 行を全デバイス分合計する。1 行も無い、または
/// 必要な項目が欠けた行があれば `None`。
#[must_use]
pub fn parse_ioreg(text: &str) -> Option<DiskTotals> {
    let mut total: Option<DiskTotals> = None;
    for line in text.lines().filter(|l| l.contains("\"Statistics\" = {")) {
        let field = |name: &str| -> Option<u64> {
            let key = format!("\"{name}\"=");
            let rest = &line[line.find(&key)? + key.len()..];
            let end = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            rest[..end].parse().ok()
        };
        let ops = field("Operations (Read)")?.checked_add(field("Operations (Write)")?)?;
        let nanos = field("Total Time (Read)")?.checked_add(field("Total Time (Write)")?)?;
        let sum = total.unwrap_or(DiskTotals { ops: 0, nanos: 0 });
        total = Some(DiskTotals {
            ops: sum.ops.checked_add(ops)?,
            nanos: sum.nanos.checked_add(nanos)?,
        });
    }
    total
}

/// コマンドの標準出力。起動失敗・時間切れ・異常終了は理由つきの `Undetermined`。
fn run_system(program: &str, args: &[&str]) -> Determination<String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    match harness_core::boundary::run_with_timeout(&mut cmd, COMMAND_TIMEOUT) {
        Determination::Known(out) => out.stdout_on_success(),
        Determination::Undetermined(why) => why.into_determination(),
    }
}

/// パースできなかった値を理由つきの `Undetermined` にする。
fn parsed<T>(what: &str, value: Option<T>) -> Determination<T> {
    match value {
        Some(v) => Determination::known(v),
        None => Determination::undetermined(format!("{what} を読み取れない")),
    }
}

fn disk_totals() -> Determination<DiskTotals> {
    match run_system(
        "/usr/sbin/ioreg",
        &["-r", "-c", "IOBlockStorageDriver", "-w0", "-d1"],
    ) {
        Determination::Known(text) => parsed("ioreg の出力", parse_ioreg(&text)),
        Determination::Undetermined(why) => why.into_determination(),
    }
}

fn sysctl_now() -> Determination<SysctlValues> {
    let args = [
        "-n",
        "vm.loadavg",
        "kern.memorystatus_vm_pressure_level",
        "kern.memorystatus_level",
        "hw.memsize",
    ];
    match run_system("/usr/sbin/sysctl", &args) {
        Determination::Known(text) => parsed("sysctl の出力", parse_sysctl(&text)),
        Determination::Undetermined(why) => why.into_determination(),
    }
}

/// 今実行中・実行待ち（状態 `R`）のスレッド数。`ps -A -M` の出力（1 行 1 スレッド）から数える。
/// プロセスの先頭スレッドの行は `USER PID TT %CPU STAT ...`、2 本目以降は空白で始まる
/// `PID %CPU STAT ...`。スレッドの行が 1 つも無ければ `None`。
#[must_use]
pub fn parse_runnable(text: &str) -> Option<u32> {
    let mut threads = 0_u32;
    let mut runnable = 0_u32;
    for line in text.lines().skip(1) {
        let column = if line.starts_with(' ') { 2 } else { 4 };
        if let Some(stat) = line.split_whitespace().nth(column) {
            threads += 1;
            runnable += u32::from(stat.starts_with('R'));
        }
    }
    (threads > 0).then_some(runnable)
}

fn runnable_now() -> Determination<u32> {
    match run_system("/bin/ps", &["-A", "-M"]) {
        Determination::Known(text) => parsed("ps の出力", parse_runnable(&text)),
        Determination::Undetermined(why) => why.into_determination(),
    }
}

fn measure(cores: Option<u32>) -> Determination<LoadSample> {
    let sys = match sysctl_now() {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return why.into_determination(),
    };
    let runnable = match runnable_now() {
        Determination::Known(n) => n,
        Determination::Undetermined(why) => return why.into_determination(),
    };
    let before = match disk_totals() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return why.into_determination(),
    };
    std::thread::sleep(DISK_WINDOW);
    let after = match disk_totals() {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => return why.into_determination(),
    };
    Determination::known(LoadSample {
        cpu_some_avg10: cores.and_then(|n| cpu_pressure(sys.load1.min(f64::from(runnable)), n)),
        memory_some_avg10: memory_pressure(sys.pressure_level),
        io_some_avg10: disk_pressure(before, after),
        mem_available_kib: Some(sys.mem_available_kib),
        cores,
    })
}

/// この Mac の今の負荷。1 つでも読めなければ [`LoadSample::unmeasured`]（制限側）にし、
/// 理由を stderr に出す。
#[must_use]
pub fn sample(cores: Option<u32>) -> LoadSample {
    match measure(cores) {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => {
            eprintln!("parallelguard: 負荷を測れない: {}", why.reason().as_str());
            LoadSample::unmeasured(cores)
        }
    }
}
