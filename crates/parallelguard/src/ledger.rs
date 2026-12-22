//! 全セッション共通の subagent 台帳（pg-load, ユーザー裁定 2026-12-10）。
//!
//! 設計判断・契約は `tests/subagent_ledger.rs` の冒頭 doc comment を参照。要点:
//!
//! - 台帳はディレクトリ 1 つ = マシン全体で共有。session_id ごとには分けない。
//! - 数えるのは `Task` / `Agent` の新規起動だけ。他ツール（Bash 含む）は台帳に触れず常に Allow。
//! - foreground は PostToolUse で返し、background は `bind_background` で agent_id を結び付けて
//!   SubagentStop で返す。ターン境界は **回収のみ**（生きている slot は消さない）。
//! - slot は台帳ではなく lock（ユーザー裁定 2026-12-10「台帳をあてにせずprocessをみる。台帳ではなく
//!   lock扱いにする」「lockはあくまで起動中で、あとはprocessをみればいいはず」）。session_dir 付きの
//!   slot は回収のたびに `session_dir/subagents/` の meta.json で実体を観測する（`slot_alive`）。
//!   SubagentStop は `hook_cancelled` になることが観測され、subagent は OS プロセスでもないため、
//!   SubagentStop / PostToolUse による解放は早期解放の補助にすぎない。
//!   meta.json に `finished` が無くても、sibling transcript `agent-<id>.jsonl` の mtime が
//!   `IDLE_THRESHOLD_SECS`（2 時間）より古いと観測できたときは終了済み扱い（kill / compaction で
//!   失われた幽霊 slot の解放, cf02732d）。mtime を観測できないときは従来どおり稼働中（制限側）。
//! - 回収は (a) 持ち主プロセスの死亡、(b) ttl 超過（session_dir 無しの slot）。持ち主の生死が `/proc` で判定できない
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
    /// hook payload の `transcript_path` から `.jsonl` を除いたディレクトリ。実体（subagent の
    /// meta.json）の観測に使う。無い slot は従来どおり owner と TTL だけで判定する。
    #[serde(default)]
    session_dir: Option<PathBuf>,
}

/// session_dir 付き slot で、meta がまだ観測できない間（起動直後）に生存とみなす秒数。
/// これを超えて meta が現れなければ起動失敗とみなして解放する。
pub const LAUNCH_GRACE_SECS: u64 = 30;

/// slot の実体（subagent の meta.json）の観測結果。
enum Observed {
    Finished,
    Running,
    /// 該当 meta が無い（`subagents/` が ENOENT の場合を含む）。
    NoMeta,
    /// meta が壊れている / 読めない / `subagents/` が読めない。判定不能 = 生存（制限側）。
    Undetermined,
}

/// `finished` が無い slot を「死んだ」とみなす transcript の無更新時間（2 時間）。
const IDLE_THRESHOLD_SECS: u64 = 2 * 3600;

/// `finished` の無い meta.json の sibling transcript（`agent-<id>.jsonl`）が
/// `IDLE_THRESHOLD_SECS` より長く更新されていなければ true。mtime が観測できない
/// （transcript 無し・読めない・未来時刻）ときは false = 従来どおり稼働中扱い（制限側）。
fn transcript_idle_over_threshold(meta_path: &Path) -> bool {
    let Some(name) = meta_path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let Some(stem) = name.strip_suffix(".meta.json") else {
        return false;
    };
    let jsonl = meta_path.with_file_name(format!("{stem}.jsonl"));
    let Ok(modified) = std::fs::metadata(&jsonl).and_then(|m| m.modified()) else {
        return false;
    };
    match std::time::SystemTime::now().duration_since(modified) {
        Ok(age) => age.as_secs() > IDLE_THRESHOLD_SECS,
        Err(_) => false,
    }
}

/// meta.json 1 件を `tool_use_id` に照らして読む。`None` は「この slot の meta ではない」。
fn read_meta(path: &Path, tool_use_id: &str) -> Option<Observed> {
    match harness_core::boundary::read_to_string(path) {
        Determination::Known(Some(t)) => match serde_json::from_str::<serde_json::Value>(&t) {
            Ok(v) => {
                if v.get("toolUseId").and_then(|x| x.as_str()) == Some(tool_use_id) {
                    if v.get("finished").and_then(|x| x.as_bool()) == Some(true)
                        || transcript_idle_over_threshold(path)
                    {
                        Some(Observed::Finished)
                    } else {
                        Some(Observed::Running)
                    }
                } else {
                    None
                }
            }
            Err(_) => Some(Observed::Undetermined),
        },
        Determination::Known(None) => None,
        Determination::Undetermined(_) => Some(Observed::Undetermined),
    }
}

/// `session_dir/subagents/` の meta.json から slot の実体を観測する。
fn observe(slot: &Slot, session_dir: &Path) -> Observed {
    let subagents = session_dir.join("subagents");
    if let Some(id) = &slot.agent_id {
        let direct = subagents.join(format!("agent-{id}.meta.json"));
        if let Some(o) = read_meta(&direct, &slot.tool_use_id) {
            if !matches!(o, Observed::Undetermined) {
                return o;
            }
        }
    }
    let entries = match harness_core::boundary::read_dir_entries_checked(&subagents) {
        Determination::Known(Some(e)) => e,
        Determination::Known(None) => return Observed::NoMeta,
        Determination::Undetermined(_) => return Observed::Undetermined,
    };
    let mut running = false;
    let mut undetermined = false;
    for path in entries {
        let is_meta = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".meta.json"));
        if !is_meta {
            continue;
        }
        match read_meta(&path, &slot.tool_use_id) {
            Some(Observed::Finished) => return Observed::Finished,
            Some(Observed::Running) => running = true,
            Some(Observed::Undetermined) => undetermined = true,
            Some(Observed::NoMeta) | None => {}
        }
    }
    if running || undetermined {
        // 壊れた meta は toolUseId を確かめられない。解放側へ倒さない。
        return if running {
            Observed::Running
        } else {
            Observed::Undetermined
        };
    }
    Observed::NoMeta
}

/// slot が生きているか。順序: owner 死亡 → 実体の観測 → 起動猶予（session_dir 無しは TTL）。
fn slot_alive(s: &Slot, now: u64, ttl: u64) -> bool {
    if !owner_alive(s.owner_pid) {
        return false;
    }
    let Some(dir) = &s.session_dir else {
        return now.saturating_sub(s.registered_at) <= ttl;
    };
    match observe(s, dir) {
        Observed::Finished => false,
        Observed::Running | Observed::Undetermined => true,
        Observed::NoMeta => now.saturating_sub(s.registered_at) <= LAUNCH_GRACE_SECS,
    }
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

/// プロセスが生きているか。`/proc/<pid>` の有無で見る。`/proc` 自体が無い環境は
/// [`owner_alive_ps`]（`ps -p`）で見る。それも判定不能なら生きている扱い（回収しない = 制限側。
/// ttl が最終回収）。
pub(crate) fn owner_alive(pid: u32) -> bool {
    if pid == 0 {
        return true;
    }
    if !Path::new("/proc/self").exists() {
        return owner_alive_ps(pid);
    }
    Path::new("/proc").join(pid.to_string()).exists()
}

/// `/proc` が無い環境（macOS 等）では `ps -p <pid>` の終了ステータスで見る。
/// 0 = 生きている、1 = 存在しない（= 死んでいる）。起動失敗・シグナル死・その他の
/// ステータスは判定不能なので生きている扱い（回収しない = 制限側。ttl が最終回収）。
fn owner_alive_ps(pid: u32) -> bool {
    let mut cmd = std::process::Command::new("ps");
    cmd.args(["-p", &pid.to_string()]);
    match harness_core::boundary::run(&mut cmd) {
        Determination::Known(out) => out.code() != 1,
        Determination::Undetermined(_) => true,
    }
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
        self.lock_n(LOCK_ATTEMPTS)
    }

    /// `lock` の試行回数指定版。boundary（人間の prompt を止めてはならない経路）は 1 回だけ試す。
    fn lock_n(&self, attempts: u32) -> io::Result<Guard> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("ledger.lock"))?;
        for _ in 0..attempts {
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
        doc.slots.retain(|s| slot_alive(s, now, ttl));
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

    /// 起動要求を判定する。`limit` は `load::admission_limit` の結果。
    /// `now` は unix 秒（テストで固定するため注入）。
    /// `Task` / `Agent` 以外は台帳に触れず Allow。台帳が使えなければ Deny。
    #[must_use]
    pub fn acquire(&self, req: &Acquire<'_>, limit: u32, now: u64) -> Admit {
        self.acquire_in(req, None, limit, now)
    }

    /// [`Ledger::acquire`] に、slot の実体を観測する `session_dir`（hook payload の
    /// `transcript_path` から `.jsonl` を除いたディレクトリ）を記録する版。slot は「台帳」ではなく
    /// lock として扱い、回収のたびに `session_dir/subagents/` の meta.json で生死を観測する
    /// （ユーザー裁定 2026-12-10）。判定順は [`slot_alive`]。
    #[must_use]
    pub fn acquire_in(
        &self,
        req: &Acquire<'_>,
        session_dir: Option<&Path>,
        limit: u32,
        now: u64,
    ) -> Admit {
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
                session_dir: session_dir.map(Path::to_path_buf),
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

    /// `session_boundary` のロックを 1 回しか試さない版（待たない）。人間の prompt に応える
    /// boundary hook（UserPromptSubmit / Stop / SessionStart）用: ロックが取れなければ回収を
    /// 見送って `Err` を返す（呼び出し側が events に記録して exit 0 する）。gate（Agent / Task の
    /// 台帳判定）のロック待ち `LOCK_ATTEMPTS` / `LOCK_DELAY` は変えない。
    ///
    /// # Errors
    /// ロックが取れない、または台帳 IO 不能時。
    pub fn session_boundary_nowait(&self, now: u64) -> io::Result<()> {
        let _g = self.lock_n(1)?;
        let mut doc = self.load()?;
        self.reclaim(&mut doc, now);
        self.save(&doc)
    }

    /// 回収後の生存 slot 数。IO 不能は Err（0 に潰さない）。
    ///
    /// # Errors
    /// 台帳 IO 不能時。
    pub fn live_count(&self, now: u64) -> io::Result<usize> {
        self.with_doc(now, |doc| doc.slots.len())
    }
}
