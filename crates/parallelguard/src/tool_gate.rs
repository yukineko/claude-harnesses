//! 負荷に基づくツール呼び出しの deny（どのツールに適用するかは呼び出し側 `main.rs` の decide が振り分ける。
//! main の Agent / Task 以外のツールは負荷で止めない）。

use crate::load::LoadSample;
use std::time::{Duration, Instant};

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

/// 過負荷の理由。`None` = 余裕あり。測れない（`None` の項目・NaN）は理由付きの過負荷。
fn overload_reason(sample: &LoadSample, o: &Overload) -> Option<String> {
    let psi = [
        ("cpu", sample.cpu_some_avg10),
        ("memory", sample.memory_some_avg10),
        ("io", sample.io_some_avg10),
    ];
    for (name, v) in psi {
        match v {
            None => return Some(format!("PSI {name} を測定できない")),
            Some(x) if x.is_nan() => return Some(format!("PSI {name} が NaN")),
            Some(x) if x >= o.psi_deny_at => {
                return Some(format!(
                    "PSI {name} some avg10 = {x:.1} >= {:.1}",
                    o.psi_deny_at
                ))
            }
            Some(_) => {}
        }
    }
    match sample.mem_available_kib {
        None => Some("MemAvailable を測定できない".to_string()),
        Some(kib) if kib < o.mem_available_min_kib => Some(format!(
            "MemAvailable = {kib} KiB < {} KiB",
            o.mem_available_min_kib
        )),
        Some(_) => None,
    }
}

/// PreToolUse 1 件の判定。この関数自体はツール名を区別しない。どの呼び出しに適用するか（main の Agent / Task と subagent 内のツール）は `main.rs` の decide が決める。
/// 過負荷・測れない（sample に `None` / NaN がある）は Deny。reason に「再試行」を含める。
/// `tool_name` は reason の表示にだけ使い、判定には使わない（除外リストを持たない）。
#[must_use]
pub fn gate_decision(sample: &LoadSample, o: &Overload, tool_name: &str) -> ToolDecision {
    match overload_reason(sample, o) {
        None => ToolDecision::Allow,
        Some(why) => ToolDecision::Deny(format!(
            "parallelguard: マシンが過負荷のため {tool_name} を保留しました（{why}）。\
             時間を空けて再試行してください。"
        )),
    }
}

/// hook timeout に対して残す余裕。timeout の 1/4、ただし 50ms 以上。
fn timeout_margin(hook_timeout: Duration) -> Duration {
    (hook_timeout / 4).max(Duration::from_millis(50))
}

/// 負荷が下がるまで `poll` 間隔で `sampler` を呼んで待つ。待つのは高々 `budget`、かつ
/// **必ず `hook_timeout` より前**（余裕を残して）に返す。下がれば Allow、間に合わなければ Deny。
/// 測れない状態が続く場合も Deny（timeout 切れの allow 扱いを避けるため、待ち切らずに返す）。
#[must_use]
pub fn wait_for_headroom(
    sampler: &mut dyn FnMut() -> LoadSample,
    o: &Overload,
    budget: Duration,
    poll: Duration,
    hook_timeout: Duration,
) -> ToolDecision {
    let start = Instant::now();
    let limit = budget.min(hook_timeout.saturating_sub(timeout_margin(hook_timeout)));
    let poll = poll.max(Duration::from_millis(1));
    loop {
        let sample = sampler();
        let why = match overload_reason(&sample, o) {
            None => return ToolDecision::Allow,
            Some(why) => why,
        };
        if start.elapsed() + poll > limit {
            return ToolDecision::Deny(format!(
                "parallelguard: マシンが過負荷のため保留しました（{why}。{:?} 待っても下がらず）。\
                 時間を空けて再試行してください。",
                start.elapsed()
            ));
        }
        std::thread::sleep(poll);
    }
}
