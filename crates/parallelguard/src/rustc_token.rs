//! マシン全体の同時 rustc 数を flock トークンで抑える（pg-load, ユーザー裁定 2026-12-10）。
//!
//! cargo の `build.rustc-wrapper` から `parallelguard rustc-wrapper <rustc> <args...>` として
//! 呼ばれる。上限超過は deny ではなく **待機**（解放後に進む）。トークン機構そのものが壊れた
//! （ロックファイルを作れない等）ときは **同時 1 本** に縮退する（無制限にはしない）。
//! 子の終了コードはそのまま返す。

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

/// 1 rustc あたりに見込むコア数。
const CORES_PER_RUSTC: u32 = 2;
/// 1 rustc あたりに見込む MemAvailable（KiB）。2 GiB。
const KIB_PER_RUSTC: u64 = 2 * 1024 * 1024;
/// 待機中のポーリング間隔。
const POLL: Duration = Duration::from_millis(50);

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
/// 2 も使えないときだけ上限を強制できない（`try_acquire` は常に成功する）。この最終段は
/// ファイルシステムもソケットも使えない環境であり、テストでは観測できていない。
#[derive(Debug)]
pub struct TokenPool {
    slots: Vec<PathBuf>,
    degraded: bool,
    limit: u32,
    /// 縮退時の abstract socket 名（fallback ロックファイルが作れなかったときだけ使う）。
    abstract_name: Option<String>,
}

#[derive(Debug)]
enum Held {
    File(#[allow(dead_code)] File),
    #[cfg(target_os = "linux")]
    Socket(#[allow(dead_code)] std::os::unix::net::UnixListener),
    Unenforced,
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

    #[cfg(target_os = "linux")]
    fn try_acquire_socket(&self) -> Option<Token> {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::{SocketAddr, UnixListener};
        let Some(name) = &self.abstract_name else {
            return Some(Token {
                _held: Held::Unenforced,
            });
        };
        let Ok(addr) = SocketAddr::from_abstract_name(name.as_bytes()) else {
            return Some(Token {
                _held: Held::Unenforced,
            });
        };
        match UnixListener::bind_addr(&addr) {
            Ok(l) => Some(Token {
                _held: Held::Socket(l),
            }),
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => None,
            Err(_) => Some(Token {
                _held: Held::Unenforced,
            }),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn try_acquire_socket(&self) -> Option<Token> {
        Some(Token {
            _held: Held::Unenforced,
        })
    }

    /// 空くまで待って取る（deny はしない）。
    #[must_use]
    pub fn acquire(&self) -> Token {
        loop {
            if let Some(t) = self.try_acquire() {
                return t;
            }
            sleep(POLL);
        }
    }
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

/// `argv[0]` を子として起動し、**終了コードをそのまま返す**。起動前にトークンを 1 つ取り、
/// 子の終了まで保持する。起動できなければ非 0（127）。シグナル死は 128 + signal。
#[must_use]
pub fn run_wrapper(pool: &TokenPool, argv: &[OsString]) -> i32 {
    let Some((prog, args)) = argv.split_first() else {
        return 127;
    };
    let _token = pool.acquire();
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
