//! 全セッション共通の subagent 台帳（pg-load, ユーザー裁定 2026-12-10）。
//!
//! 設計判断・契約は `tests/subagent_ledger.rs` の冒頭 doc comment を参照。要点:
//!
//! - 台帳はディレクトリ 1 つ = マシン全体で共有。session_id ごとには分けない。
//! - 数えるのは `Task` / `Agent` の新規起動だけ。他ツール（Bash 含む）は台帳に触れず常に Allow。
//! - foreground は PostToolUse で返し、background は `bind_background` で agent_id を結び付けて
//!   SubagentStop で返す。ターン境界は **回収のみ**（生きている slot は消さない）。
//! - 回収は (a) 持ち主プロセスの死亡、(b) ttl 超過。持ち主の生死が `/proc` で判定できない
//!   （`/proc/<pid>` の存在を観測できない）ときは **生きているものとして残す**（ttl で回収）。
//! - 台帳の IO 不能・破損・ロック取得不能は Deny（判定不能は制限側）。`live_count` は Err を返す。
//!   破損した台帳は自動では捨てない（自動で捨てると過少計上 = fail-open になる）。
//!   復旧は `ledger.json` の手動削除。

use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;

/// 台帳（ディレクトリ 1 つ = マシン全体で共有。session_id ごとには分けない）。
#[derive(Debug, Clone)]
pub struct Ledger {
    dir: PathBuf,
    ttl_secs: u64,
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

const LOCK_ATTEMPTS: u32 = 200;
const LOCK_DELAY: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Slot {
    session_id: String,
    tool_use_id: String,
    owner_pid: u32,
    registered_at: u64,
    #[serde(default)]
    agent_id: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Doc {
    slots: Vec<Slot>,
}

/// 台帳ロック。drop で解放（`File` を閉じると flock が外れる）。
struct Guard {
    _file: File,
}

/// 台帳ツール名か（`Task` / `Agent` のみ）。
#[must_use]
pub fn consumes_slot(tool_name: &str) -> bool {
    matches!(tool_name, "Task" | "Agent")
}

/// プロセスが生きているか。`/proc/<pid>` の有無で見る。`/proc` 自体が無い環境は判定不能なので
/// 生きているものとして扱う（回収しない = 制限側。ttl が最終回収）。
pub(crate) fn owner_alive(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    if !Path::new("/proc/self").exists() {
        return true;
    }
    Path::new("/proc").join(pid.to_string()).exists()
}

impl Ledger {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            ttl_secs: DEFAULT_TTL_SECS,
        }
    }

    /// slot 寿命を差し替える（テスト用）。
    #[must_use]
    pub fn with_ttl(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = ttl_secs;
        self
    }

    fn doc_path(&self) -> PathBuf {
        self.dir.join("ledger.json")
    }

    fn lock(&self) -> io::Result<Guard> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("ledger.lock"))?;
        for _ in 0..LOCK_ATTEMPTS {
            match file.try_lock() {
                Ok(()) => return Ok(Guard { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => sleep(LOCK_DELAY),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
        Err(io::Error::other(
            "ledger lock を取れなかった（他プロセスが保持し続けている）",
        ))
    }

    fn load(&self) -> io::Result<Doc> {
        match harness_core::boundary::read_to_string(&self.doc_path()) {
            Determination::Known(Some(t)) => serde_json::from_str(&t).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("台帳 {} が壊れている: {e}", self.doc_path().display()),
                )
            }),
            Determination::Known(None) => Ok(Doc::default()),
            Determination::Undetermined(u) => Err(io::Error::other(format!(
                "台帳 {} を読めない: {u}",
                self.doc_path().display()
            ))),
        }
    }

    fn save(&self, doc: &Doc) -> io::Result<()> {
        let body = serde_json::to_string(doc).map_err(io::Error::other)?;
        let tmp = self.dir.join(format!("ledger.tmp.{}", std::process::id()));
        let res = (|| {
            let mut f = File::create(&tmp)?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, self.doc_path())
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    fn reclaim(&self, doc: &mut Doc, now: u64) {
        let ttl = self.ttl_secs;
        doc.slots
            .retain(|s| now.saturating_sub(s.registered_at) <= ttl && owner_alive(s.owner_pid));
    }

    /// ロック下で `f` を実行し、変更があれば保存する。
    fn with_doc<T>(&self, now: u64, f: impl FnOnce(&mut Doc) -> T) -> io::Result<T> {
        let _g = self.lock()?;
        let mut doc = self.load()?;
        self.reclaim(&mut doc, now);
        let out = f(&mut doc);
        self.save(&doc)?;
        Ok(out)
    }

    /// 回収（TTL・持ち主の死活）を**しない**読み書き。release / bind は「今」を知らない
    /// （呼び出し側が時刻を持たない）ので、偽の時刻で回収すると生きている slot まで消える。
    /// 回収は時刻を持つ `acquire` / `session_boundary` / `live_count` だけが行う。
    fn mutate<T>(&self, f: impl FnOnce(&mut Doc) -> T) -> io::Result<T> {
        let _g = self.lock()?;
        let mut doc = self.load()?;
        let out = f(&mut doc);
        self.save(&doc)?;
        Ok(out)
    }

    /// pg-agentlock の署名スタブ（RED 用・未実装）。slot を lock として扱い、`session_dir`
    /// （hook payload の `transcript_path` から `.jsonl` を除いたディレクトリ）の
    /// `subagents/agent-<id>.meta.json` で生存を観測する契約は
    /// `tests/pg_agentlock_red_20261210.rs` を参照。現状は `session_dir` を無視して
    /// `acquire` に委譲するだけ（= 契約は未達で、RED テストはそのせいで落ちる）。
    #[must_use]
    pub fn acquire_in(
        &self,
        req: &Acquire<'_>,
        session_dir: Option<&Path>,
        limit: u32,
        now: u64,
    ) -> Admit {
        let _ = session_dir;
        self.acquire(req, limit, now)
    }

    /// 起動要求を判定する。`limit` は `load::admission_limit` の結果。
    /// `now` は unix 秒（テストで固定するため注入）。
    /// `Task` / `Agent` 以外は台帳に触れず Allow。台帳が使えなければ Deny。
    #[must_use]
    pub fn acquire(&self, req: &Acquire<'_>, limit: u32, now: u64) -> Admit {
        if !consumes_slot(req.tool_name) {
            return Admit::Allow;
        }
        let res = self.with_doc(now, |doc| {
            if doc.slots.iter().any(|s| s.tool_use_id == req.tool_use_id) {
                // 同じ tool_use_id の再判定は二重計上しない
                return Admit::Allow;
            }
            let live = doc.slots.len();
            if live >= limit.max(1) as usize {
                return Admit::Deny(format!(
                    "subagent の同時起動上限に達しています（稼働中 {live} / 上限 {limit}。負荷から動的に決まる値）。\
                     稼働中の subagent が終わってから再試行してください。"
                ));
            }
            doc.slots.push(Slot {
                session_id: req.session_id.to_string(),
                tool_use_id: req.tool_use_id.to_string(),
                owner_pid: req.owner_pid,
                registered_at: now,
                agent_id: None,
            });
            Admit::Allow
        });
        match res {
            Ok(a) => a,
            Err(e) => Admit::Deny(format!(
                "subagent 台帳を読み書きできないため判定不能（制限側に倒して deny）: {e}。再試行してください。"
            )),
        }
    }

    /// PostToolUse（`run_in_background == false`）: slot を返す。
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn release_foreground(&self, session_id: &str, tool_use_id: &str) -> io::Result<()> {
        self.mutate(|doc| {
            doc.slots
                .retain(|s| !(s.tool_use_id == tool_use_id && s.session_id == session_id));
        })
    }

    /// PostToolUse（`run_in_background == true`）: slot は返さず agent_id を結び付ける。
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn bind_background(
        &self,
        session_id: &str,
        tool_use_id: &str,
        agent_id: &str,
    ) -> io::Result<()> {
        self.mutate(|doc| {
            for s in &mut doc.slots {
                if s.tool_use_id == tool_use_id && s.session_id == session_id {
                    s.agent_id = Some(agent_id.to_string());
                }
            }
        })
    }

    /// SubagentStop: agent_id に結び付いた slot を返す。
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn release_agent(&self, agent_id: &str) -> io::Result<()> {
        self.mutate(|doc| {
            doc.slots
                .retain(|s| s.agent_id.as_deref() != Some(agent_id));
        })
    }

    /// UserPromptSubmit / Stop / SessionStart: **回収だけ**（死んだ持ち主・期限切れ）。
    /// 生きている slot は、自分のものも他セッションのものも消さない。
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn session_boundary(&self, _session_id: &str, now: u64) -> io::Result<()> {
        self.with_doc(now, |_| ())
    }

    /// 回収後の生存 slot 数。IO 不能は Err（0 に潰さない）。
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn live_count(&self, now: u64) -> io::Result<usize> {
        self.with_doc(now, |doc| doc.slots.len())
    }
}
