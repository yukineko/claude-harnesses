//! 全セッション共通の subagent 台帳（スタブ。実装者が置き換える）。
//!
//! 設計判断・契約は `tests/subagent_ledger.rs` の冒頭 doc comment を参照。

use std::io;
use std::path::PathBuf;

/// 台帳（ディレクトリ 1 つ = マシン全体で共有。session_id ごとには分けない）。
#[derive(Debug, Clone)]
pub struct Ledger {
    #[allow(dead_code)]
    dir: PathBuf,
}

/// PreToolUse 1 件分の起動要求。
#[derive(Debug, Clone)]
pub struct Acquire<'a> {
    pub session_id: &'a str,
    /// `Bash` / `Task` / `Agent` など。`Task` と `Agent` だけが台帳を消費する。
    pub tool_name: &'a str,
    pub tool_use_id: &'a str,
    /// slot の持ち主（Claude セッション）のプロセス ID。死んでいれば slot は回収される。
    pub owner_pid: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admit {
    Allow,
    Deny(String),
}

/// 既定の slot 寿命（秒）。これを超えた slot は回収される。
pub const DEFAULT_TTL_SECS: u64 = 6 * 60 * 60;

impl Ledger {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// slot 寿命を差し替える（テスト用）。
    #[must_use]
    pub fn with_ttl(self, _ttl_secs: u64) -> Self {
        self
    }

    /// 起動要求を判定する。`limit` は `load::admission_limit` の結果。
    /// `now` は unix 秒（テストで固定するため注入）。
    /// （スタブ: 常に Deny）
    #[must_use]
    pub fn acquire(&self, _req: &Acquire<'_>, _limit: u32, _now: u64) -> Admit {
        Admit::Deny("stub".to_string())
    }

    /// PostToolUse（`run_in_background == false`）: slot を返す。（スタブ: 何もしない）
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn release_foreground(&self, _session_id: &str, _tool_use_id: &str) -> io::Result<()> {
        Ok(())
    }

    /// PostToolUse（`run_in_background == true`）: slot は返さず agent_id を結び付ける。
    /// （スタブ: 何もしない）
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn bind_background(
        &self,
        _session_id: &str,
        _tool_use_id: &str,
        _agent_id: &str,
    ) -> io::Result<()> {
        Ok(())
    }

    /// SubagentStop: agent_id に結び付いた slot を返す。（スタブ: 何もしない）
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn release_agent(&self, _agent_id: &str) -> io::Result<()> {
        Ok(())
    }

    /// UserPromptSubmit / Stop / SessionStart: **回収だけ**（死んだ持ち主・期限切れ）。
    /// 生きている slot は、自分のものも他セッションのものも消さない。（スタブ: 何もしない）
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn session_boundary(&self, _session_id: &str, _now: u64) -> io::Result<()> {
        Ok(())
    }

    /// 回収後の生存 slot 数。IO 不能は Err（0 に潰さない）。（スタブ: 常に 999）
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn live_count(&self, _now: u64) -> io::Result<usize> {
        Ok(999)
    }
}
