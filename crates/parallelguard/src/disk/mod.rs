//! disk governor — ディスク逼迫時の段階的な自動対処（ユーザー裁定 2026-12-10）。
//!
//! **このファイルは RED 段階のスタブである。** 型と関数シグネチャは仕様（`tests/disk_*.rs`）が
//! 固定する API で、本体は「テストが落ちる値」を返す最小のスタブ（`STUB(disk-gov)` 印）。
//! 実装は別 agent が行う。スタブの戻り値は意図的に誤り（判定を持たない・何もしない）。
//!
//! # 段階
//! - `classify`（空きだけで決まる）: `Ok` / `L1`（< t1）/ `L2`（< t2）。`L3`/`L4` は
//!   片付けても足りないときに `run_governor` が昇格して到達する。
//! - L1 安全な片付け → L2 全体 pause（pause したまま継続）→ L3 より踏み込んだ片付け
//!   （salvage 検証後のみ）→ L4 報告して停止。
//!
//! # 保全の不変条件（テストで固定）
//! 判定不能（git status 失敗・liveness 不明・salvage 失敗・空き測定不能）は削除側へ倒さない。

use std::io;
use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;

/// 段階。順序比較できる（`Ok < L1 < L2 < L3 < L4`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Ok,
    L1,
    L2,
    L3,
    L4,
}

/// 空きバイト数の閾値（注入値。数値は裁定にないので既定を持たない）。
/// 不変条件: `0 < t2 < t1`（床なし clamp は「常に合格」になるので `new` が拒否する）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Thresholds {
    t1: u64,
    t2: u64,
}

impl Thresholds {
    /// STUB(disk-gov): 検証せず常に Ok を返す（RED: `0 < t2 < t1` を強制しない）。
    pub fn new(t1: u64, t2: u64) -> Result<Self, String> {
        Ok(Thresholds { t1, t2 })
    }
    pub fn t1(&self) -> u64 {
        self.t1
    }
    pub fn t2(&self) -> u64 {
        self.t2
    }
}

/// 監視対象マウントの既定。`/mnt/c`（vhdx の実体がある C:）を含む。
/// STUB(disk-gov): 空を返す。
pub fn default_mounts() -> Vec<PathBuf> {
    Vec::new()
}

#[derive(Debug, Clone)]
pub struct Config {
    pub mounts: Vec<PathBuf>,
    pub thresholds: Thresholds,
}

/// 空き容量の観測点（マウント 1 つ分）。測れなければ `Undetermined`。
pub trait FreeProbe {
    fn free_bytes(&self, mount: &Path) -> Determination<u64>;
}

/// 実機プローブ（`df -P` 等）。STUB(disk-gov): 常に Undetermined。
pub struct DfProbe;

impl FreeProbe for DfProbe {
    fn free_bytes(&self, _mount: &Path) -> Determination<u64> {
        Determination::undetermined("STUB(disk-gov): DfProbe not implemented")
    }
}

/// 複数マウントの最小の空き。1 つでも測れなければ / マウントが空集合なら `Undetermined`。
/// STUB(disk-gov): 常に u64::MAX（= 十分に空いている、という誤った答え）。
pub fn min_free(_mounts: &[PathBuf], _probe: &dyn FreeProbe) -> Determination<u64> {
    Determination::known(u64::MAX)
}

/// 空きだけから決まる段階（`Ok`/`L1`/`L2` のみ返す）。`free < t1` で L1、`free < t2` で L2
/// （境界値は「下回る」= 厳密に小さい）。`Undetermined` は `Ok` にならない（>= L1）。
/// STUB(disk-gov): 常に Ok。
pub fn classify(_free: &Determination<u64>, _th: &Thresholds) -> Level {
    Level::Ok
}

/// 全体 pause（build の freeze + ツール呼び出しの deny）の抽象。
pub trait Pauser {
    fn pause(&self) -> io::Result<()>;
    fn resume(&self) -> io::Result<()>;
}

/// salvage の保存先の抽象。`put` の成功だけでは足りず、`get` で読み戻して一致を確認するまで
/// 元データを消してはならない。
pub trait Salvage {
    fn put(&self, name: &str, bytes: &[u8]) -> io::Result<()>;
    fn get(&self, name: &str) -> io::Result<Vec<u8>>;
}

/// ディレクトリ保存の実装。STUB(disk-gov): put は常に Err。
pub struct DirSalvage {
    pub dir: PathBuf,
}

impl DirSalvage {
    pub fn new(dir: PathBuf) -> Self {
        DirSalvage { dir }
    }
}

impl Salvage for DirSalvage {
    fn put(&self, _name: &str, _bytes: &[u8]) -> io::Result<()> {
        Err(io::Error::other("STUB(disk-gov): DirSalvage::put"))
    }
    fn get(&self, name: &str) -> io::Result<Vec<u8>> {
        std::fs::read(self.dir.join(name))
    }
}

/// 稼働中のセッションが使っているパス（cwd・scratchpad 等）。
/// あるパス P が「稼働中」= いずれかの live path L について `L.starts_with(P)`。
/// 取得できなければ `Undetermined`（= 何が稼働中か分からない → セッション依存物は消さない）。
pub trait Liveness {
    fn live_paths(&self) -> Determination<Vec<PathBuf>>;
}

/// plugin cache の「古いバージョン dir」の列挙（本番は `scripts/prune-plugin-cache.py` の
/// hold 判定をラップする想定）。実行直前に再問い合わせされる（TOCTOU）。
pub trait PluginCache {
    fn stale_versions(&self) -> Determination<Vec<PathBuf>>;
}

/// 片付け対象の場所。
#[derive(Debug, Clone)]
pub struct Paths {
    /// main の作業ツリー（このリポジトリ。worktree の親 repo でもある）。**中身は消さない。**
    pub main_repo: PathBuf,
    pub main_branch: String,
    /// worktree を置くディレクトリ群（他リポジトリの worktree も混在しうる）。
    pub worktree_roots: Vec<PathBuf>,
    /// 死んだセッションの temp 置き場（直下 1 階層 = 1 セッション）。
    pub temp_roots: Vec<PathBuf>,
    /// scratchpad 置き場（直下 1 階層 = 1 セッション）。
    pub scratchpad_roots: Vec<PathBuf>,
    /// governor 状態・監査ログ・ロックの置き場。
    pub state_dir: PathBuf,
}

/// 外界への接点（すべて注入可能）。
pub struct Ports<'a> {
    pub probe: &'a dyn FreeProbe,
    pub pauser: &'a dyn Pauser,
    pub salvage: &'a dyn Salvage,
    pub liveness: &'a dyn Liveness,
    pub plugin_cache: &'a dyn PluginCache,
}

/// 削除の単位。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// worktree 配下の `target/`（再生成可能）。引数は worktree のパス。
    WorktreeTarget(PathBuf),
    /// worktree 全体（`git worktree remove`）。
    Worktree(PathBuf),
    Branch(String),
    CacheVersion(PathBuf),
    /// 死んだセッションの temp / scratchpad dir。
    SessionDir(PathBuf),
}

impl Target {
    /// 監査ログ・報告に出す人間可読の識別子（パスまたは branch 名）。
    pub fn display(&self) -> String {
        match self {
            Target::WorktreeTarget(p)
            | Target::Worktree(p)
            | Target::CacheVersion(p)
            | Target::SessionDir(p) => p.display().to_string(),
            Target::Branch(b) => b.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanItem {
    pub target: Target,
    pub reason: String,
    /// true = 実行前に salvage の書き込みと読み戻し検証が要る。
    pub salvage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub level: Level,
    pub items: Vec<PlanItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Deleted {
        target: Target,
        reason: String,
        /// salvage した場合の保存名（`Salvage::get` で読める）。
        salvaged: Option<String>,
    },
    Kept {
        what: String,
        reason: String,
    },
    Paused,
    PauseFailed(String),
    Resumed,
    Halted,
}

/// 1 回の governor 実行の記録（時系列順の `events`）。
#[derive(Debug, Clone)]
pub struct Report {
    pub initial_free: Determination<u64>,
    pub final_free: Determination<u64>,
    /// 到達した最高の段階。
    pub reached: Level,
    /// L4 で止まっている。
    pub halted: bool,
    pub events: Vec<Event>,
}

impl Report {
    /// 人間向け報告（何を消したか / 何を残したか / なぜ足りないか）。
    /// STUB(disk-gov): 空文字。
    pub fn render(&self) -> String {
        String::new()
    }
}

/// `level` で安全に消せる候補を列挙する（削除はしない）。判定不能な対象は plan に入れない。
/// STUB(disk-gov): 空の plan。
pub fn plan_cleanup(_paths: &Paths, _ports: &Ports, level: Level) -> Plan {
    Plan {
        level,
        items: Vec::new(),
    }
}

/// plan を実行する。**各 item は削除の直前に再検証**する（TOCTOU）。再検証で不適格になった /
/// 判定不能になった / salvage が検証できなかった item は消さず `Event::Kept` にする。
/// STUB(disk-gov): 何もしない。
pub fn execute_plan(_paths: &Paths, _ports: &Ports, _plan: &Plan) -> Vec<Event> {
    Vec::new()
}

/// 段階的エスカレーション本体。監査ログ（`audit_log_path`）と状態（`read_state`）を書く。
/// STUB(disk-gov): 何もせず Ok を報告する。
pub fn run_governor(_paths: &Paths, _cfg: &Config, _ports: &Ports) -> Report {
    Report {
        initial_free: Determination::known(u64::MAX),
        final_free: Determination::known(u64::MAX),
        reached: Level::Ok,
        halted: false,
        events: Vec::new(),
    }
}

/// 永続化される governor 状態。`Halted` = L4 で止まっている（観測可能）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GovState {
    Idle,
    Paused,
    Halted,
}

/// 状態ファイルを読む。無ければ `Known(Idle)`、読めない・壊れていれば `Undetermined`。
/// STUB(disk-gov): 常に Idle。
pub fn read_state(_state_dir: &Path) -> Determination<GovState> {
    Determination::known(GovState::Idle)
}

/// PreToolUse の deny 用。`Halted` なら `Known(Some(理由))`、そうでなければ `Known(None)`、
/// 状態が読めない / 壊れていれば `Undetermined`（呼び出し側は deny に倒す）。
/// STUB(disk-gov): 常に Known(None)。
pub fn deny_reason_if_halted(_state_dir: &Path) -> Determination<Option<String>> {
    Determination::known(None)
}

/// 監査ログ（JSON Lines。削除 1 件 = 1 行: `target` / `kind` / `reason`）の場所。
pub fn audit_log_path(state_dir: &Path) -> PathBuf {
    state_dir.join("disk-governor.log")
}

/// governor 多重起動防止の単一ロック（drop で解放）。
#[derive(Debug)]
pub struct GovernorLock {
    /// 実装ではロックを持つ `File`（drop で解放）。スタブでは構築されない。
    _file: Option<std::fs::File>,
}

/// ロックを取る。取れれば `Known(Some)`、他が保持中なら `Known(None)`、
/// ロック機構自体が失敗（state_dir が書けない等）なら `Undetermined`。
/// STUB(disk-gov): 常に Known(None)。
pub fn try_lock(_state_dir: &Path) -> Determination<Option<GovernorLock>> {
    Determination::known(None)
}
