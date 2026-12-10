//! マシン全体の同時 rustc 数を flock トークンで抑える（pg-load, ユーザー裁定 2026-12-10）。
//!
//! cargo の `build.rustc-wrapper` から `parallelguard rustc-wrapper <rustc> <args...>` として
//! 呼ばれる。上限超過は deny ではなく **待機**（解放後に進む）。トークン機構そのものが壊れた
//! （ロックファイルを作れない等）ときは **同時 1 本** に縮退する（無制限にはしない）。
//! flock も abstract socket も使えない最終段は /proc を走査し、自分より古い他の
//! `parallelguard rustc-wrapper` がいなくなるまで待つ（`Held::Unenforced` は廃止済み）。
//! 子の終了コードはそのまま返す。

use harness_core::boundary;
use harness_core::verdict::Determination;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

/// 1 rustc あたりに見込むコア数。
const CORES_PER_RUSTC: u32 = 2;
/// 1 rustc あたりに見込む MemAvailable（KiB）。2 GiB。
const KIB_PER_RUSTC: u64 = 2 * 1024 * 1024;
/// 待機中のポーリング間隔。
const POLL: Duration = Duration::from_millis(50);
/// procscan 段の待ち上限の既定（秒）。`PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS` で上書き。
pub const PROCSCAN_DEFAULT_TIMEOUT_SECS: u64 = 600;
/// procscan 待機中のポーリング間隔（/proc 全走査は重いので flock より粗く）。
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

/// flock トークンのプール（`dir` 配下に N 個のロックファイル）。
///
/// 縮退（`dir` を使えない）時は、`dir` のパスから決まる fallback で同時 1 本を保つ:
/// 1. `temp_dir()` 配下の fallback ロックファイル（flock）
/// 2. それも作れなければ Linux の abstract unix socket 名（ファイルシステム不要）
///
/// 2 も使えない（または socket の bind が AddrInUse 以外で失敗した）ときは /proc 走査:
/// 自分より古い他の wrapper がいなくなるまで待つ（[`other_wrappers_running`]）。
/// 上限なしで通す経路は無い（判定不能は待つ側）。
#[derive(Debug)]
pub struct TokenPool {
    slots: Vec<PathBuf>,
    degraded: bool,
    limit: u32,
    /// 縮退時の abstract socket 名（fallback ロックファイルが作れなかったときだけ使う）。
    abstract_name: Option<String>,
    /// procscan 段で走査する /proc の root（`None` は実 `/proc`）。
    procscan_root: Option<PathBuf>,
    /// 直近の `try_acquire` が procscan 段で待たされた（None を返した）か。
    procscan_waiting: AtomicBool,
    /// 直近の procscan 待ちが判定不能だった理由（`Known(true)` なら `None`）。
    procscan_why: Mutex<Option<String>>,
    /// procscan 段の待ち上限。到達したら `acquire_bounded` は `Err(WaitTimeout)`。
    procscan_timeout: Duration,
}

/// procscan 段の待ちが上限に達した（rustc は起動しない）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitTimeout {
    pub secs: u64,
    /// 最後の待ちが判定不能（走査不能等）だったときの理由。先行 wrapper が実在したなら `None`。
    pub undetermined: Option<String>,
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

#[derive(Debug)]
enum Held {
    File(#[allow(dead_code)] File),
    #[cfg(target_os = "linux")]
    Socket(#[allow(dead_code)] std::os::unix::net::UnixListener),
    /// procscan 段で「自分より古い他 wrapper がいない」と確認できた。保持するものは無い。
    ProcScan,
}

/// 取得済みトークン。drop で解放される（`File` / listener の close で外れる）。
#[derive(Debug)]
pub struct Token {
    _held: Held,
}

fn fnv(path: &Path) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.to_string_lossy().bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

impl TokenPool {
    /// `limit` 個（0 は 1 に clamp）のプールを `dir` に開く。`dir` を作れない・ロックファイルを
    /// 作れないときは **縮退**（実効上限 1, `is_degraded() == true`）。
    #[must_use]
    pub fn open(dir: &Path, limit: u32) -> Self {
        let limit = limit.max(1);
        if let Some(slots) = create_slots(dir, limit) {
            return Self {
                slots,
                degraded: false,
                limit,
                abstract_name: None,
                procscan_root: None,
                procscan_waiting: AtomicBool::new(false),
                procscan_why: Mutex::new(None),
                procscan_timeout: Duration::from_secs(PROCSCAN_DEFAULT_TIMEOUT_SECS),
            };
        }
        let key = fnv(dir);
        let fallback =
            std::env::temp_dir().join(format!("parallelguard-rustc-degraded-{key:016x}.lock"));
        let file_ok = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&fallback)
            .is_ok();
        Self {
            slots: if file_ok { vec![fallback] } else { Vec::new() },
            degraded: true,
            limit: 1,
            abstract_name: if file_ok {
                None
            } else {
                Some(format!("parallelguard-rustc-degraded-{key:016x}"))
            },
            procscan_root: None,
            procscan_waiting: AtomicBool::new(false),
            procscan_why: Mutex::new(None),
            procscan_timeout: Duration::from_secs(PROCSCAN_DEFAULT_TIMEOUT_SECS),
        }
    }

    /// procscan 段の待ち上限を設定する（既定 600 秒）。
    #[must_use]
    pub fn with_procscan_timeout(mut self, timeout: Duration) -> Self {
        self.procscan_timeout = timeout;
        self
    }

    /// flock スロットも abstract socket も使えない状態の pool（`proc_root` を走査して待つだけ）。
    /// 実効上限 1・`is_degraded() == true`。`try_acquire` は [`other_wrappers_running`] が
    /// `Known(false)` のときだけ `Some`、`Known(true)` / `Undetermined` は `None`。
    #[must_use]
    pub fn open_procscan_only(proc_root: &Path) -> Self {
        Self {
            slots: Vec::new(),
            degraded: true,
            limit: 1,
            abstract_name: None,
            procscan_root: Some(proc_root.to_path_buf()),
            procscan_waiting: AtomicBool::new(false),
            procscan_why: Mutex::new(None),
            procscan_timeout: Duration::from_secs(PROCSCAN_DEFAULT_TIMEOUT_SECS),
        }
    }

    #[must_use]
    pub fn effective_limit(&self) -> u32 {
        if self.degraded {
            1
        } else {
            self.limit
        }
    }

    #[must_use]
    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    /// 待たずに 1 つ取る。空きが無ければ `None`。
    #[must_use]
    pub fn try_acquire(&self) -> Option<Token> {
        for p in &self.slots {
            let Ok(f) = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(p)
            else {
                continue;
            };
            if f.try_lock().is_ok() {
                return Some(Token {
                    _held: Held::File(f),
                });
            }
        }
        if self.slots.is_empty() {
            return self.try_acquire_socket();
        }
        None
    }

    /// 自分より古い他 wrapper が無いと確認できたときだけ取れる（それ以外は待つ）。
    fn try_acquire_procscan(&self) -> Option<Token> {
        let root = self
            .procscan_root
            .as_deref()
            .unwrap_or_else(|| Path::new("/proc"));
        match other_wrappers_running(root, std::process::id()) {
            Determination::Known(false) => Some(Token {
                _held: Held::ProcScan,
            }),
            Determination::Known(true) => self.procscan_wait(None),
            // 判定不能は「いる」と同じ制限側（待つ）。理由は timeout 時に報告する。
            Determination::Undetermined(why) => self.procscan_wait(Some(why.reason().as_str())),
        }
    }

    fn procscan_wait(&self, why: Option<&str>) -> Option<Token> {
        self.procscan_waiting.store(true, Ordering::Relaxed);
        *self
            .procscan_why
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = why.map(str::to_owned);
        None
    }

    fn uses_procscan(&self) -> bool {
        self.slots.is_empty() && self.abstract_name.is_none()
    }

    #[cfg(target_os = "linux")]
    fn try_acquire_socket(&self) -> Option<Token> {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::{SocketAddr, UnixListener};
        let Some(name) = &self.abstract_name else {
            return self.try_acquire_procscan();
        };
        let Ok(addr) = SocketAddr::from_abstract_name(name.as_bytes()) else {
            return self.try_acquire_procscan();
        };
        match UnixListener::bind_addr(&addr) {
            Ok(l) => Some(Token {
                _held: Held::Socket(l),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => None,
            Err(_) => self.try_acquire_procscan(),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn try_acquire_socket(&self) -> Option<Token> {
        self.try_acquire_procscan()
    }

    /// 空くまで待って取る。procscan 段で待った時間が `procscan_timeout` に達したら
    /// `Err(WaitTimeout)`（rustc は起動させない）。flock / socket 段の待ちには上限を設けない。
    ///
    /// # Errors
    /// procscan 段の待ちが上限に達したとき。
    pub fn acquire_bounded(&self) -> Result<Token, WaitTimeout> {
        let mut since: Option<Instant> = None;
        loop {
            self.procscan_waiting.store(false, Ordering::Relaxed);
            if let Some(t) = self.try_acquire() {
                return Ok(t);
            }
            if self.procscan_waiting.load(Ordering::Relaxed) {
                let start = *since.get_or_insert_with(Instant::now);
                if start.elapsed() >= self.procscan_timeout {
                    return Err(WaitTimeout {
                        secs: self.procscan_timeout.as_secs(),
                        undetermined: self
                            .procscan_why
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .clone(),
                    });
                }
            }
            sleep(if self.procscan_waiting.load(Ordering::Relaxed) {
                PROCSCAN_POLL
            } else {
                POLL
            });
        }
    }

    /// 空くまで待って取る（deny はしない。上限なし。procscan 段の上限が要るなら `acquire_bounded`）。
    #[must_use]
    pub fn acquire(&self) -> Token {
        loop {
            if let Some(t) = self.try_acquire() {
                return t;
            }
            sleep(if self.uses_procscan() {
                PROCSCAN_POLL
            } else {
                POLL
            });
        }
    }
}

/// `<proc_root>/<pid>/cmdline` から「`self_pid` より古い（または古さ不明の）他の
/// `parallelguard rustc-wrapper` が存在するか」を返す。
///
/// 意味は「他の wrapper がいるか」ではなく **「自分より古い他 wrapper がいるか」**。待機者自身も
/// wrapper なので、単に「他がいる」で待つと 2 本の待機者が互いを見て永久に待つ（相互待ち）。
/// 古さの全順序（`/proc/<pid>/stat` の starttime=field 22、同値は pid の小さい方が古い）で
/// 最古の wrapper は誰も待たないので必ず進む。
///
/// 判定不能は制限側（待つ側）に倒す:
/// - 他 wrapper の stat が読めない・解析できない → その wrapper は「自分より古い」。
/// - 自分の stat が読めない・解析できない → 自分を最も新しいとみなす（他 wrapper が全員いなくなるまで待つ）。
/// - root が読めない（無い場合も含む）・cmdline が読めない pid があり、古い wrapper を確認できなかった
///   → `Undetermined`（呼び出し側は「いる」と扱う）。
///
/// wrapper 判定: argv[0] の basename が `parallelguard` かつ argv[1..] に `rustc-wrapper` を含む。
/// cmdline は `boundary::read_to_string` 経由なので UTF-8 でない cmdline は読めない pid（`Undetermined`
/// 側）として扱う。
pub fn other_wrappers_running(proc_root: &Path, self_pid: u32) -> Determination<bool> {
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
        let older = match (starttime(proc_root, pid), self_key) {
            (Some(t), Some(me)) => (t, pid) < me,
            // 他の stat 不明 → 古いとみなす / 自分の stat 不明 → 自分が最新
            _ => true,
        };
        if older {
            return Determination::known(true);
        }
    }
    match unreadable {
        Some(why) => Determination::undetermined(why),
        None => Determination::known(false),
    }
}

fn is_wrapper_cmdline(cmd: &str) -> bool {
    let mut it = cmd.split('\0');
    let Some(argv0) = it.next() else {
        return false;
    };
    let base = argv0.rsplit('/').next().unwrap_or(argv0);
    base == "parallelguard" && it.any(|a| a == "rustc-wrapper")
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

fn create_slots(dir: &Path, limit: u32) -> Option<Vec<PathBuf>> {
    fs::create_dir_all(dir).ok()?;
    let mut v = Vec::new();
    for i in 0..limit {
        let p = dir.join(format!("slot-{i}.lock"));
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&p)
            .ok()?;
        v.push(p);
    }
    Some(v)
}

/// procscan 待ちが上限に達したときの終了コード（非 0。rustc は起動しない）。
pub const WAIT_TIMEOUT_EXIT: i32 = 124;

/// `argv[0]` を子として起動し、**終了コードをそのまま返す**。起動前にトークンを 1 つ取り、
/// 子の終了まで保持する。起動できなければ非 0（127）。シグナル死は 128 + signal。
#[must_use]
pub fn run_wrapper(pool: &TokenPool, argv: &[OsString]) -> i32 {
    let Some((prog, args)) = argv.split_first() else {
        return 127;
    };
    let _token = match pool.acquire_bounded() {
        Ok(t) => t,
        Err(WaitTimeout { secs, undetermined }) => {
            eprintln!("parallelguard: rustc-wrapper が {secs} 秒待っても先行 wrapper が終わらない");
            if let Some(why) = undetermined {
                eprintln!("parallelguard: /proc 走査は判定不能のまま: {why}");
            }
            return WAIT_TIMEOUT_EXIT;
        }
    };
    // raw-io-ratchet の reviewed exception（2026-12-10、baseline 38 -> 39）:
    // rustc-wrapper は rustc の stdout/stderr を cargo にそのまま流し、終了コードを
    // そのまま返す必要がある。出力を取り込む `harness_core::boundary::run` では
    // cargo の診断ストリームが変わるため使えない。起動失敗（Err）は 127 = 非 0（制限側）。
    match Command::new(prog).args(args).status() {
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

/// **スタブ（RED 用・pg-rustcscan）**: lock ファイルを使わず `/proc` の生きている
/// `parallelguard rustc-wrapper`（自分を含む）を古い順（starttime、同値は pid の小さい方が古い）に
/// 並べ、上位 `limit` 本に `self_pid` が入っていれば `Known(true)` を返す関数の署名だけ。
/// 実装は未着手なので常に `Undetermined` を返す（テストを assert 失敗で RED にするため）。
pub fn may_run(proc_root: &Path, self_pid: u32, limit: u32) -> Determination<bool> {
    let _ = (proc_root, self_pid, limit);
    Determination::undetermined("may_run は未実装のスタブ（pg-rustcscan）")
}
