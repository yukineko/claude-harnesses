//! 高負荷が続いたときの退避 → kill（ユーザー裁定 2026-12-10）。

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
/// （観測できていない事実で kill しない）。
///
/// 「窓を覆う」= 窓内の最古サンプルから最新までの幅が
/// `sustained_secs - sustained_secs / min_samples` 以上（標本間隔 1 つ分のずれを許す。
/// 実機のサンプリング時刻が窓の始点にちょうど乗ることは期待できないため）。
#[must_use]
pub fn should_escalate(history: &[(u64, Option<f64>)], p: &EscalationPolicy) -> bool {
    let Some(&(last, _)) = history.last() else {
        return false;
    };
    let start = last.saturating_sub(p.sustained_secs);
    let window: Vec<&(u64, Option<f64>)> = history.iter().filter(|(t, _)| *t >= start).collect();
    if window.len() < p.min_samples.max(1) {
        return false;
    }
    let all_high = window
        .iter()
        .all(|(_, v)| matches!(v, Some(x) if !x.is_nan() && *x >= p.high_at));
    if !all_high {
        return false;
    }
    let earliest = window.iter().map(|(t, _)| *t).min().unwrap_or(last);
    let slack = p.sustained_secs / (p.min_samples.max(1) as u64);
    last - earliest >= p.sustained_secs.saturating_sub(slack)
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
#[must_use]
pub fn pick_target<'a>(c: &'a [Candidate], s: Selector<'_>) -> Option<&'a Candidate> {
    if c.is_empty() {
        return None;
    }
    s(c).and_then(|i| c.get(i))
}

/// 既定の対象選択（ユーザー裁定 2026-12-10）: BuildScope があれば必ずそれ、無いときだけ
/// ClaudeSession。複数あるときの tie-break は固定しない。空なら None。
#[must_use]
pub fn default_selector(c: &[Candidate]) -> Option<usize> {
    c.iter()
        .position(|x| x.kind == CandidateKind::BuildScope)
        .or_else(|| {
            c.iter()
                .position(|x| x.kind == CandidateKind::ClaudeSession)
        })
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
pub fn escalate_if_needed(
    history: &[(u64, Option<f64>)],
    p: &EscalationPolicy,
    candidates: &[Candidate],
    selector: Selector<'_>,
    note: &mut dyn FnMut(&Candidate) -> io::Result<()>,
    kill: &mut dyn FnMut(&Candidate) -> io::Result<()>,
) -> Outcome {
    if !should_escalate(history, p) {
        return Outcome::NotNeeded;
    }
    let Some(target) = pick_target(candidates, selector) else {
        return Outcome::NoTarget;
    };
    if let Err(e) = note(target) {
        return Outcome::NoteFailedNotKilled(format!(
            "退避ノートを書けないため kill しない（{}）: {e}",
            target.label
        ));
    }
    match kill(target) {
        Ok(()) => Outcome::Killed(target.pid),
        Err(e) => Outcome::KillFailed(format!(
            "{} (pid {}) の kill に失敗: {e}",
            target.label, target.pid
        )),
    }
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
/// 書けないとき。
pub fn write_rescue_note(dir: &Path, s: &RescueSnapshot) -> io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    let safe: String = s
        .session_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = dir.join(format!("rescue-{safe}-{}.md", s.taken_at));
    let mut body = String::new();
    body.push_str("# parallelguard rescue note\n\n");
    body.push_str(&format!("- session_id: {}\n", s.session_id));
    body.push_str(&format!("- target: {}\n", s.target_label));
    body.push_str(&format!("- cwd: {}\n", s.cwd));
    body.push_str(&format!("- taken_at: {}\n", s.taken_at));
    body.push_str("\n## pressure history (unix_secs, psi some avg10)\n\n");
    for (t, v) in &s.pressure_history {
        body.push_str(&format!("- {t}: {v:.2}\n"));
    }
    body.push_str(
        "\n再開: `claude --resume <session_id>` の後、ctxrot restore でこのノートを読み戻す。\n",
    );
    let mut f = std::fs::File::create(&path)?;
    f.write_all(body.as_bytes())?;
    f.sync_all()?;
    Ok(path)
}
