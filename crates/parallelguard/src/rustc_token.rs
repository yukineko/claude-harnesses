//! マシン全体の同時 rustc 数を flock トークンで抑える（スタブ。実装者が置き換える）。

use std::ffi::OsString;
use std::path::Path;

/// コア数・MemAvailable(KiB) から同時 rustc 数 N を決める純関数。常に >= 1。
/// どちらかが `None`（測れない）なら 1。（スタブ: 0 を返す = 契約違反）
#[must_use]
pub fn token_limit(_cores: Option<u32>, _mem_available_kib: Option<u64>) -> u32 {
    0
}

/// flock トークンのプール（`dir` 配下に N 個のロックファイル）。
#[derive(Debug)]
pub struct TokenPool {
    _private: (),
}

/// 取得済みトークン。drop で解放される。
#[derive(Debug)]
pub struct Token {
    _private: (),
}

impl TokenPool {
    /// `limit` 個（0 は 1 に clamp）のプールを `dir` に開く。`dir` を作れない・ロックファイルを
    /// 作れないときは **縮退**（実効上限 1, `is_degraded() == true`）。（スタブ）
    #[must_use]
    pub fn open(_dir: &Path, _limit: u32) -> Self {
        Self { _private: () }
    }

    #[must_use]
    pub fn effective_limit(&self) -> u32 {
        0
    }

    #[must_use]
    pub fn is_degraded(&self) -> bool {
        false
    }

    /// 待たずに 1 つ取る。空きが無ければ `None`。（スタブ: 常に Some = 上限なし）
    #[must_use]
    pub fn try_acquire(&self) -> Option<Token> {
        Some(Token { _private: () })
    }

    /// 空くまで待って取る（deny はしない）。（スタブ: 待たずに返す）
    #[must_use]
    pub fn acquire(&self) -> Token {
        Token { _private: () }
    }
}

/// `argv[0]` を子として起動し、**終了コードをそのまま返す**。起動前にトークンを 1 つ取り、
/// 子の終了まで保持する。起動できなければ非 0。（スタブ: 常に 127）
#[must_use]
pub fn run_wrapper(_pool: &TokenPool, _argv: &[OsString]) -> i32 {
    127
}

// スタブ: 実装では flock を保持する File を解放する。Drop を持つことでテストの `drop(token)` が
// 意味を持つ（clippy::drop_non_drop 回避）。
impl Drop for Token {
    fn drop(&mut self) {}
}
