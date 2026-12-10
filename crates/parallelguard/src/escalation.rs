//! 高負荷が続いたときの退避 → kill（スタブ。実装者が置き換える）。

use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EscalationPolicy {
    /// これ以上を「高負荷」とみなす PSI
    pub high_at: f64,
    /// 高負荷がこの秒数続いたら対象
    pub sustained_secs: u64,
    /// 窓内に必要な最小サンプル数（1 点の山で発火させない）
    pub min_samples: usize,
}

/// `history`: (unix 秒, PSI。`None` = 測れなかった)、時刻昇順。最後のサンプルを「今」とする。
/// 窓 = `[last - sustained_secs, last]`。窓が `sustained_secs` を覆い、`min_samples` 以上あり、
/// 窓内の全サンプルが **観測された** `>= high_at` のときだけ true。`None` を含む窓は false
/// （観測できていない事実で kill しない）。（スタブ: 常に false）
#[must_use]
pub fn should_escalate(_history: &[(u64, Option<f64>)], _p: &EscalationPolicy) -> bool {
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CandidateKind {
    BuildScope,
    ClaudeSession,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub pid: u32,
    pub kind: CandidateKind,
    pub label: String,
}

/// 対象選択（プラガブル）。候補列から 1 つの index を返す。選び方は固定しない。
pub type Selector<'a> = &'a dyn Fn(&[Candidate]) -> Option<usize>;

/// `selector` の選択を検証して返す。範囲外・None は `None`（panic しない）。
/// （スタブ: 常に None）
#[must_use]
pub fn pick_target<'a>(_c: &'a [Candidate], _s: Selector<'_>) -> Option<&'a Candidate> {
    None
}

/// 既定の対象選択（ユーザー裁定 2026-12-10）: BuildScope があれば必ずそれ、無いときだけ
/// ClaudeSession。複数あるときの tie-break は固定しない。空なら None。
/// （スタブ: 常に None）
#[must_use]
pub fn default_selector(_c: &[Candidate]) -> Option<usize> {
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    NotNeeded,
    NoTarget,
    Killed(u32),
    /// 退避ノートが書けなかったので kill していない
    NoteFailedNotKilled(String),
    KillFailed(String),
}

/// 判定 → 対象選択 → **退避ノート成功後にのみ** kill。
/// （スタブ: 常に NotNeeded）
pub fn escalate_if_needed(
    _history: &[(u64, Option<f64>)],
    _p: &EscalationPolicy,
    _candidates: &[Candidate],
    _selector: Selector<'_>,
    _note: &mut dyn FnMut(&Candidate) -> io::Result<()>,
    _kill: &mut dyn FnMut(&Candidate) -> io::Result<()>,
) -> Outcome {
    Outcome::NotNeeded
}

/// 退避ノートに載せる決定論的スナップショット（LLM は使わない）。
#[derive(Debug, Clone, PartialEq)]
pub struct RescueSnapshot {
    pub session_id: String,
    pub target_label: String,
    pub cwd: String,
    pub taken_at: u64,
    pub pressure_history: Vec<(u64, f64)>,
}

/// `dir` に退避ノートを書いて fsync し、そのパスを返す。同じ入力は同じ内容。
/// 内容に session_id と target_label を含む。`dir` に書けなければ Err。
///
/// # Errors
/// 書けないとき。（スタブ: 常に Err）
pub fn write_rescue_note(_dir: &Path, _s: &RescueSnapshot) -> io::Result<PathBuf> {
    Err(io::Error::other("stub"))
}
