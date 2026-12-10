//! 負荷に基づく全ツール呼び出しの deny（スタブ。実装者が置き換える）。

use crate::load::LoadSample;
use std::time::Duration;

/// 過負荷判定のしきい値。値は呼び出し側が決める（この crate は発明しない）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overload {
    /// cpu / memory / io の `some avg10` のどれかがこれ以上なら過負荷
    pub psi_deny_at: f64,
    /// MemAvailable がこれ未満なら過負荷
    pub mem_available_min_kib: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolDecision {
    Allow,
    Deny(String),
}

/// PreToolUse 1 件の判定。**対象は全ツール**（Bash / Task / Agent / Read ... 区別しない）。
/// 過負荷・測れない（sample に `None` がある）は Deny。reason に「再試行」を含める。
/// （スタブ: 常に Allow）
#[must_use]
pub fn gate_decision(_sample: &LoadSample, _o: &Overload, _tool_name: &str) -> ToolDecision {
    ToolDecision::Allow
}

/// 負荷が下がるまで `poll` 間隔で `sampler` を呼んで待つ。待つのは高々 `budget`、かつ
/// **必ず `hook_timeout` より前**（余裕を残して）に返す。下がれば Allow、間に合わなければ Deny。
/// （スタブ: 即 Allow）
#[must_use]
pub fn wait_for_headroom(
    _sampler: &mut dyn FnMut() -> LoadSample,
    _o: &Overload,
    _budget: Duration,
    _poll: Duration,
    _hook_timeout: Duration,
) -> ToolDecision {
    ToolDecision::Allow
}
