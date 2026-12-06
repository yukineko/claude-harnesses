//! Build the advisory routing-memory summary injected at UserPromptSubmit, so
//! the main loop (and the interpreter it briefs) is aware of what models have
//! worked before. Advisory only — never decisive on its own.

use std::collections::BTreeMap;

use crate::store::Episode;

/// True if the prompt looks like coding / orchestration work worth routing.
pub fn looks_actionable(prompt: &str) -> bool {
    let p = prompt.to_lowercase();
    [
        "condukt",
        "implement",
        "refactor",
        "fix",
        "add ",
        "build",
        "migrate",
        "feature",
        "実装",
        "修正",
        "リファクタ",
        "追加",
        "機能",
    ]
    .iter()
    .any(|k| p.contains(k))
}

/// `class` of harvest rows ("a merge landed and no fix/revert followed"). They
/// are merge churn, not verifier verdicts, and are never pooled into a model's
/// verifier pass rate.
const MERGE_CLASS: &str = "merge";

/// Per-model tally: verifier verdicts and merge churn kept apart.
#[derive(Default)]
struct Tally {
    v_n: usize,
    v_passes: usize,
    cost_n: usize,
    cost_total: f64,
    m_n: usize,
    m_clean: usize,
}

/// One-block per-model pass-rate summary from the store, capped to `limit` bytes.
#[cfg(test)]
pub fn summary(episodes: &[Episode], limit: usize) -> Option<String> {
    summary_with_skipped(episodes, 0, limit)
}

/// Like [`summary`], and reports `skipped` store lines that could not be
/// parsed (a corrupted store must not read as a smaller, healthy one). With no
/// episodes the banner is still produced when lines were skipped.
pub fn summary_with_skipped(episodes: &[Episode], skipped: usize, limit: usize) -> Option<String> {
    if episodes.is_empty() && skipped == 0 {
        return None;
    }
    // The average cost covers MEASURED verifier episodes only (backlog
    // 55fb3861): an episode with `cost_usd = None` is unmeasured, not free.
    let mut agg: BTreeMap<String, Tally> = BTreeMap::new();
    for e in episodes {
        let t = agg.entry(e.model.clone()).or_default();
        if e.class == MERGE_CLASS {
            t.m_n += 1;
            if e.pass {
                t.m_clean += 1;
            }
            continue;
        }
        t.v_n += 1;
        if e.pass {
            t.v_passes += 1;
        }
        if let Some(c) = e.cost_usd {
            t.cost_n += 1;
            t.cost_total += c;
        }
    }
    let mut lines = vec![format!(
        "[fugu-router] {} routing episode(s) recorded — per-model outcomes:",
        episodes.len()
    )];
    if skipped > 0 {
        lines.push(format!(
            "  WARNING: skipped {skipped} unparseable store line(s); the tallies below exclude them"
        ));
    }
    for (m, t) in &agg {
        let avg = if t.cost_n > 0 {
            format!(
                "avg ${:.4} (n={})",
                t.cost_total / t.cost_n as f64,
                t.cost_n
            )
        } else {
            "cost unmeasured".to_string()
        };
        if t.v_n > 0 {
            lines.push(format!(
                "  {m}: {}/{} pass ({:.0}%), {avg}",
                t.v_passes,
                t.v_n,
                t.v_passes as f64 / t.v_n as f64 * 100.0,
            ));
        } else {
            lines.push(format!("  {m}: verifier pass rate unmeasured, {avg}"));
        }
        if t.m_n > 0 {
            lines.push(format!(
                "  merge churn {m}: {}/{} clean (no fix/revert followed)",
                t.m_clean, t.m_n
            ));
        }
    }
    lines.push(
        "Run `fugu-router route --file <decomp.json>` to set suggested_model per task.".into(),
    );
    let mut out = lines.join("\n");
    if limit > 0 && out.len() > limit {
        let mut cut = limit;
        while !out.is_char_boundary(cut) {
            cut -= 1;
        }
        out.truncate(cut);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_store_injects_nothing() {
        assert!(summary(&[], 1500).is_none());
    }

    /// backlog 55fb3861: an episode with no recorded cost is unmeasured, not
    /// free — the injected per-model average covers measured episodes only.
    #[test]
    fn summary_average_excludes_unmeasured_cost() {
        let eps: Vec<Episode> = [
            r#"{"title":"a","model":"sonnet","pass":true,"cost_usd":2.0}"#,
            r#"{"title":"b","model":"sonnet","pass":true}"#,
        ]
        .iter()
        .map(|l| serde_json::from_str(l).expect("episode json"))
        .collect();
        let s = summary(&eps, 0).expect("summary");
        assert!(
            s.contains("avg $2.0000"),
            "unmeasured episode averaged in as $0 (would give $1.0000): {s}"
        );
    }

    #[test]
    fn summary_reports_unmeasured_instead_of_zero_average() {
        let eps: Vec<Episode> =
            vec![
                serde_json::from_str(r#"{"title":"b","model":"sonnet","pass":true}"#)
                    .expect("episode json"),
            ];
        let s = summary(&eps, 0).expect("summary");
        assert!(
            !s.contains("avg $0.0000") && s.contains("cost unmeasured"),
            "no measured cost must be shown as unmeasured, not $0: {s}"
        );
    }

    #[test]
    fn actionable_detection() {
        assert!(looks_actionable("/condukt implement the parser"));
        assert!(looks_actionable("認証を実装して"));
        assert!(!looks_actionable("what time is it"));
    }
}
