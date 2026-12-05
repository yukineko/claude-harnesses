//! `stats` aggregation: per-model verifier verdicts, merge churn and measured
//! cost, with every undefined rate left unmeasured (`None`/`null`), never 0.

use serde_json::json;

use crate::store;

/// Running sum of MEASURED costs only (backlog 55fb3861). An episode whose
/// `cost_usd` is `None` (unmeasured) never enters it — folding it in as `0.0`
/// would pull the average toward "free". `avg()` is `None` when nothing was
/// measured, so no aggregate can report an unmeasured bucket as `$0`.
#[derive(Default, Clone, Copy)]
pub(crate) struct CostSum {
    pub(crate) n: usize,
    pub(crate) total: f64,
}

impl CostSum {
    pub(crate) fn add(&mut self, cost: Option<f64>) {
        if let Some(c) = cost {
            self.n += 1;
            self.total += c;
        }
    }
    pub(crate) fn avg(&self) -> Option<f64> {
        (self.n > 0).then(|| self.total / self.n as f64)
    }
}

/// Human rendering of a [`CostSum`] average: `$x.xxxx (n=k)` or `unmeasured`.
pub(crate) fn fmt_avg_cost(c: &CostSum) -> String {
    match c.avg() {
        Some(a) => format!("${a:.4} (n={})", c.n),
        None => "unmeasured".to_string(),
    }
}

/// `class` of the harvest rows ("a merge landed and no fix/revert followed").
/// They measure merge churn, not a verifier verdict, and are never pooled with
/// verifier pass/fail.
const MERGE_CLASS: &str = "merge";

/// Per-model aggregate for `stats`. Verifier verdicts (every class except
/// merge) and merge churn are separate populations; cost is averaged over
/// verifier rows with a measured cost only.
#[derive(Default, Clone, Copy)]
pub(crate) struct ModelAgg {
    /// Verifier-verdict episodes and passes among them.
    v_n: usize,
    v_passes: usize,
    /// Cost of verifier episodes (measured only).
    cost: CostSum,
    /// Verifier episodes with a measured cost, passes among them, cost total.
    cvp_n: usize,
    cvp_passes: usize,
    cvp_total: f64,
    /// Merge-churn rows and clean ones (no fix/revert followed).
    m_n: usize,
    m_clean: usize,
}

impl ModelAgg {
    fn pass_rate(&self) -> Option<f64> {
        (self.v_n > 0).then(|| self.v_passes as f64 / self.v_n as f64)
    }
    fn clean_rate(&self) -> Option<f64> {
        (self.m_n > 0).then(|| self.m_clean as f64 / self.m_n as f64)
    }
    /// Measured cost per verified pass; `None` (unmeasured) with no measured
    /// verdict row or no pass among them.
    fn cost_per_pass(&self) -> Option<f64> {
        (self.cvp_passes > 0).then(|| self.cvp_total / self.cvp_passes as f64)
    }
}

/// Per-model aggregate for `stats`.
pub(crate) fn model_stats(eps: &[store::Episode]) -> std::collections::BTreeMap<String, ModelAgg> {
    let mut agg: std::collections::BTreeMap<String, ModelAgg> = std::collections::BTreeMap::new();
    for e in eps {
        let s = agg.entry(e.model.clone()).or_default();
        if e.class == MERGE_CLASS {
            s.m_n += 1;
            if e.pass {
                s.m_clean += 1;
            }
            continue;
        }
        s.v_n += 1;
        if e.pass {
            s.v_passes += 1;
        }
        s.cost.add(e.cost_usd);
        if let Some(c) = e.cost_usd {
            s.cvp_n += 1;
            s.cvp_total += c;
            if e.pass {
                s.cvp_passes += 1;
            }
        }
    }
    agg
}

/// JSON rendering of a [`model_stats`] table. `count`/`passes`/`pass_rate`
/// are the verifier population only (merge rows live under `merge_churn`);
/// every rate with no denominator is `null`, never 0.
pub(crate) fn model_stats_json(
    agg: &std::collections::BTreeMap<String, ModelAgg>,
) -> serde_json::Map<String, serde_json::Value> {
    agg.iter()
        .map(|(m, a)| {
            (
                m.clone(),
                json!({
                    "count": a.v_n,
                    "passes": a.v_passes,
                    "pass_rate": a.pass_rate(),
                    // `null` when no verifier episode of this model has a measured cost.
                    "avg_cost_usd": a.cost.avg(),
                    "cost_samples": a.cost.n,
                    "verifier": {
                        "n": a.v_n,
                        "passes": a.v_passes,
                        "pass_rate": a.pass_rate(),
                    },
                    "merge_churn": {
                        "n": a.m_n,
                        "clean": a.m_clean,
                        "clean_rate": a.clean_rate(),
                    },
                    "cost_per_verified_pass": {
                        "n": a.cvp_n,
                        "usd": a.cost_per_pass(),
                    },
                }),
            )
        })
        .collect()
}

fn fmt_rate(num: usize, den: usize) -> String {
    if den == 0 {
        "unmeasured".to_string()
    } else {
        format!("{num}/{den} ({:.0}%)", num as f64 / den as f64 * 100.0)
    }
}

pub(crate) fn print_model_rows(agg: &std::collections::BTreeMap<String, ModelAgg>) {
    for (m, a) in agg {
        println!(
            "  {m:<6} verifier {} pass  avg {}  cost/pass {}",
            fmt_rate(a.v_passes, a.v_n),
            fmt_avg_cost(&a.cost),
            a.cost_per_pass()
                .map_or_else(|| "unmeasured".to_string(), |c| format!("${c:.4}")),
        );
        if a.m_n > 0 {
            println!(
                "         merge churn {} clean (no fix/revert followed)",
                fmt_rate(a.m_clean, a.m_n)
            );
        }
    }
}

/// Load the store for a report command: an unreadable store is an error (not
/// an empty history) and the count of skipped malformed lines is returned so
/// the report can show it.
pub(crate) fn load_for_report(
    cfg: &crate::config::Config,
) -> anyhow::Result<(Vec<store::Episode>, usize)> {
    use anyhow::Context;
    let path = cfg.store_path();
    store::load_report(&path).with_context(|| format!("reading {}", path.display()))
}
