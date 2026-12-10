//! マシン全体の同時 rustc 数を `/proc` 走査で抑える（pg-rustcscan, ユーザー裁定 2026-12-10）。
//!
//! cargo の `build.rustc-wrapper` から `parallelguard rustc-wrapper <rustc> <args...>` として
//! 呼ばれる。lock ファイルも abstract socket も使わない。生きている `parallelguard rustc-wrapper`
//! （自分を含む）を古い順（`/proc/<pid>/stat` の starttime、同値は pid の小さい方が古い）に並べ、
//! 上位 N 本に自分が入っていれば走る（[`may_run`]）。上限超過は deny ではなく **待機**。
//!
//! ユーザー裁定「lockはあくまで起動中で、あとはprocessをみればいいはず」の rustc 側の実現:
//! wrapper は起動してから rustc を spawn して終了を待つまでずっと /proc に wrapper として
//! 見えているので、それ自体が「保持中」の印になる。別途 lock は要らず、不正終了（SIGKILL 含む）
//! したプロセスは /proc から消えて自動的に数から外れる（残骸が残らない）。
//!
//! 判定不能（/proc を読めない・wrapper か判定できない pid がある）は `Undetermined` で、
//! 呼び出し側は待つ（制限側）。待ちには上限（`PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS`）があり、
//! 到達したら rustc を起動せず exit 124。子の終了コードはそのまま返す。

use harness_core::boundary;
use harness_core::verdict::Determination;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// 1 rustc あたりに見込むコア数。
const CORES_PER_RUSTC: u32 = 2;
/// 1 rustc あたりに見込む MemAvailable（KiB）。2 GiB。
const KIB_PER_RUSTC: u64 = 2 * 1024 * 1024;
/// 待ち上限の既定（秒）。`PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS` で上書き。
pub const PROCSCAN_DEFAULT_TIMEOUT_SECS: u64 = 600;
/// 待機中のポーリング間隔（/proc 全走査は軽くないので粗めに）。
const PROCSCAN_POLL: Duration = Duration::from_millis(200);

/// コア数・MemAvailable(KiB) から同時 rustc 数 N を決める純関数。常に >= 1。
/// どちらかが `None`（測れない）なら 1。コア・メモリが増えても減らない。
#[must_use]
pub fn token_limit(cores: Option<u32>, mem_available_kib: Option<u64>) -> u32 {
    let (Some(cores), Some(mem)) = (cores, mem_available_kib) else {
        return 1;
    };
    let by_cores = u64::from(cores / CORES_PER_RUSTC);
    let by_mem = mem / KIB_PER_RUSTC;
    u32::try_from(by_cores.min(by_mem).max(1)).unwrap_or(1)
}

/// `PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS` の値から待ち上限を決める。正の整数でなければ既定（600 秒）。
#[must_use]
pub fn procscan_timeout_from(value: Option<&str>) -> Duration {
    let secs = value
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(PROCSCAN_DEFAULT_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

/// 同時 rustc 数の上限と走査対象の /proc root。状態は持たない（lock ファイルなし）。
/// 「トークンを持つ」とは、自分が /proc に wrapper として見えていて、かつ [`may_run`] が
/// `Known(true)` であることにほかならない。
#[derive(Debug, Clone)]
pub struct TokenPool {
    root: PathBuf,
    limit: u32,
    /// limit を 1 に固定するモード（`PARALLELGUARD_RUSTC_TOKEN_MODE=procscan`）か。
    pinned_to_one: bool,
}

/// 取得済みの印。保持物は無い（wrapper 自身が /proc に居続けることが保持の実体）。
#[derive(Debug)]
pub struct Token(());

impl TokenPool {
    /// `root` を走査して同時 `limit` 本（0 は 1 に clamp）まで許すプール。
    #[must_use]
    pub fn open_scan(root: &Path, limit: u32) -> Self {
        Self {
            root: root.to_path_buf(),
            limit: limit.max(1),
            pinned_to_one: false,
        }
    }

    /// limit を 1 に固定したプール（`PARALLELGUARD_RUSTC_TOKEN_MODE=procscan`）。
    #[must_use]
    pub fn open_procscan_only(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            limit: 1,
            pinned_to_one: true,
        }
    }

    #[must_use]
    pub fn effective_limit(&self) -> u32 {
        self.limit
    }

    /// limit を 1 に固定しているか。
    #[must_use]
    pub fn is_degraded(&self) -> bool {
        self.pinned_to_one
    }

    /// 待たずに判定する。走れると確認できたときだけ `Some`（判定不能・待ちは `None`）。
    #[must_use]
    pub fn try_acquire(&self) -> Option<Token> {
        match may_run(&self.root, std::process::id(), self.limit) {
            Determination::Known(true) => Some(Token(())),
            _ => None,
        }
    }
}

/// `<proc_root>` の生きている `parallelguard rustc-wrapper`（`self_pid` 自身を含む）を古い順に
/// 並べ、上位 `limit`（0 は 1 に clamp）本に `self_pid` が入っているかを返す。
///
/// 古さは `/proc/<pid>/stat` の starttime（field 22）、同値は pid の小さい方が古い。
/// 判定不能は制限側に倒す:
/// - 他 wrapper の stat が読めない・解析できない → その wrapper は自分より古い。
/// - 自分の stat が読めない・解析できない → 自分を最も新しいとみなす。
/// - root が読めない（無い場合も含む）、または cmdline が読めず wrapper か判定できない pid があり、
///   かつ「自分より古い wrapper が `limit` 本に達した」と確認できなかった → `Undetermined`
///   （呼び出し側は待つ）。`limit` 本以上の古い wrapper を確認できたなら `Known(false)`。
///
/// wrapper 判定: argv[0] の basename が `rustc-wrapper`（shim symlink 経由）、または basename が
/// `parallelguard` / `parallelguard-<suffix>`（launcher が exec する native 名）かつ argv[1..] に
/// `rustc-wrapper` を含む。
/// cmdline は `boundary::read_to_string` 経由なので UTF-8 でない cmdline は読めない pid として扱う。
/// `self_pid` は cmdline を見ずに wrapper として数える。
pub fn may_run(proc_root: &Path, self_pid: u32, limit: u32) -> Determination<bool> {
    let limit = limit.max(1);
    let entries = match boundary::read_dir_entries_checked(proc_root) {
        Determination::Known(Some(e)) => e,
        Determination::Known(None) => {
            return Determination::undetermined(format!(
                "{} が存在しない: 他の wrapper を走査できない",
                proc_root.display()
            ))
        }
        Determination::Undetermined(u) => {
            return Determination::undetermined(u.reason().as_str().to_owned())
        }
    };
    let self_key = starttime(proc_root, self_pid).map(|t| (t, self_pid));
    let mut older: u32 = 0;
    let mut unreadable: Option<String> = None;
    for e in entries {
        let Some(pid) = e
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let cmd = match boundary::read_to_string(&e.join("cmdline")) {
            Determination::Known(Some(c)) => c,
            Determination::Known(None) => {
                unreadable.get_or_insert_with(|| format!("pid {pid}: cmdline が無い"));
                continue;
            }
            Determination::Undetermined(u) => {
                unreadable.get_or_insert_with(|| u.reason().as_str().to_owned());
                continue;
            }
        };
        if !is_wrapper_cmdline(&cmd) {
            continue;
        }
        let is_older = match (starttime(proc_root, pid), self_key) {
            (Some(t), Some(me)) => (t, pid) < me,
            // 他の stat 不明 → 古いとみなす / 自分の stat 不明 → 自分が最新
            _ => true,
        };
        if is_older {
            older += 1;
            if older >= limit {
                return Determination::known(false);
            }
        }
    }
    match unreadable {
        Some(why) => Determination::undetermined(why),
        None => Determination::known(true),
    }
}

/// `self_pid` より古い（または古さ不明の）他の `parallelguard rustc-wrapper` が存在するか。
/// `limit = 1` のときの [`may_run`] の逆（`Known(b)` → `Known(!b)`、`Undetermined` はそのまま。
/// 呼び出し側は判定不能を「いる」として扱う）。
pub fn other_wrappers_running(proc_root: &Path, self_pid: u32) -> Determination<bool> {
    match may_run(proc_root, self_pid, 1) {
        Determination::Known(b) => Determination::known(!b),
        Determination::Undetermined(u) => {
            Determination::undetermined(u.reason().as_str().to_owned())
        }
    }
}

fn is_wrapper_cmdline(cmd: &str) -> bool {
    let mut it = cmd.split('\0');
    let Some(argv0) = it.next() else {
        return false;
    };
    let base = argv0.rsplit('/').next().unwrap_or(argv0);
    // 新形: shim symlink 経由（argv[0] の basename が `rustc-wrapper`）。無関係な同名プログラムの
    // 誤計上は上限を厳しくする側（制限側）にしか倒れないので許容する。
    // 旧形: `parallelguard rustc-wrapper <rustc> ...`。launcher は native
    // （`parallelguard-<os>-<arch>`）を exec するので、その basename も数える。
    let parallelguard_bin = base == "parallelguard" || base.starts_with("parallelguard-");
    base == "rustc-wrapper" || (parallelguard_bin && it.any(|a| a == "rustc-wrapper"))
}

/// `<proc_root>/<pid>/stat` の starttime（field 22）。読めない・解析できなければ `None`。
/// comm に空白や括弧が入りうるので最後の ')' 以降で分割する（field 3 が先頭）。
fn starttime(proc_root: &Path, pid: u32) -> Option<u64> {
    let Determination::Known(Some(stat)) =
        boundary::read_to_string(&proc_root.join(pid.to_string()).join("stat"))
    else {
        return None;
    };
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// 待ちが上限に達したときの終了コード（非 0。rustc は起動しない）。
pub const WAIT_TIMEOUT_EXIT: i32 = 124;

/// `argv[0]` を子として起動し、**終了コードをそのまま返す**。起動前に [`may_run`] が
/// `Known(true)` になるまで poll して待つ（子の終了まで wrapper 自身が /proc に残るので別途保持は不要）。
/// 待ちが `timeout` に達したら rustc を起動せず [`WAIT_TIMEOUT_EXIT`]（理由は stderr）。
/// 起動できなければ非 0（127）。シグナル死は 128 + signal。
#[must_use]
pub fn run_wrapper(pool: &TokenPool, timeout: Duration, argv: &[OsString]) -> i32 {
    run_wrapper_scoped(pool, timeout, argv, &[])
}

/// [`run_wrapper`] と同じだが、順番が来たら `prefix`（空なら scope なし）を `argv` の前に付けて
/// 起動する（`systemd-run --user --scope ... -- <rustc> <args>`、`crate::scope`）。
/// 終了コードは透過する。
#[must_use]
pub fn run_wrapper_scoped(
    pool: &TokenPool,
    timeout: Duration,
    argv: &[OsString],
    prefix: &[OsString],
) -> i32 {
    if argv.is_empty() {
        return 127;
    }
    let full: Vec<&OsString> = prefix.iter().chain(argv.iter()).collect();
    let Some((prog, args)) = full.split_first() else {
        return 127;
    };
    let me = std::process::id();
    let start = Instant::now();
    loop {
        let why = match may_run(&pool.root, me, pool.limit) {
            Determination::Known(true) => break,
            Determination::Known(false) => None,
            // 判定不能は「走ってよい」ではない。待つ。理由は timeout 時に報告する。
            Determination::Undetermined(u) => Some(u.reason().as_str().to_owned()),
        };
        if start.elapsed() >= timeout {
            let secs = timeout.as_secs();
            eprintln!("parallelguard: rustc-wrapper が {secs} 秒待っても先行 wrapper が終わらない");
            if let Some(why) = why {
                eprintln!("parallelguard: /proc 走査は判定不能のまま: {why}");
            }
            return WAIT_TIMEOUT_EXIT;
        }
        sleep(PROCSCAN_POLL);
    }
    // raw-io-ratchet の reviewed exception（2026-12-10、baseline 38 -> 39）:
    // rustc-wrapper は rustc の stdout/stderr を cargo にそのまま流し、終了コードを
    // そのまま返す必要がある。出力を取り込む `harness_core::boundary::run` では
    // cargo の診断ストリームが変わるため使えない。起動失敗（Err）は 127 = 非 0（制限側）。
    match Command::new(prog).args(args.iter().copied()).status() {
        Ok(st) => st.code().unwrap_or_else(|| signal_code(&st)),
        Err(_) => 127,
    }
}

#[cfg(unix)]
fn signal_code(st: &std::process::ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    st.signal().map_or(1, |s| 128 + s)
}

#[cfg(not(unix))]
fn signal_code(_st: &std::process::ExitStatus) -> i32 {
    1
}
