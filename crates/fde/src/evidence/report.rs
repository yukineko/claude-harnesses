use super::*;

/// The rendered report and its completion verdict.
///
/// `text` is printed in every determined case, including an unratified
/// target. `verdict` is never `Undetermined` (an undetermined report is a
/// [`Determination::Undetermined`] with no text at all):
///
/// * `Clean` — ratified, and **every** requirement of the ratified spec is
///   RED then GREEN (no open RED).
/// * `Violation` — determined not done, with a reason naming why: the target
///   is unratified (not registered, registered but not ratified, spec changed
///   since ratification), or some requirement is unresolved (RED without
///   GREEN), unmeasured (no evidence) or PASS-only (named).
#[derive(Debug)]
pub struct Report {
    /// The human-readable report.
    pub text: String,
    /// Whether the report shows the target done (see the type docs).
    pub verdict: Verdict,
    /// Set when the report halts on an undetermined requirement of a
    /// ratified DELEGATED target (spec fde-delegate-all R8, ruling F20a):
    /// the facts the `stopped` review entry records. `None` otherwise.
    pub stopped: Option<Stopped>,
}

/// What the `stopped` review entry needs from a halted delegated report.
#[derive(Debug, Clone)]
pub struct Stopped {
    /// Spec fingerprint.
    pub fingerprint: String,
    /// Ratification epoch (the ratified HEAD; see `postreview::epoch_of`).
    pub epoch: String,
    /// The delegation record.
    pub delegated: Box<crate::delegate::Delegation>,
    /// `(requirement id, verbatim reason)` of every undetermined requirement.
    pub undetermined: Vec<(String, String)>,
}

/// The line a complete delegated target's report prints (fde-delegate-all R7).
const POST_REVIEW_LINE: &str = "事後レビュー: 人間のレビュー待ち (ブロックしない)";

/// Render a human-readable report of `target`'s ratification and evidence,
/// with its completion verdict (see [`Report`]).
///
/// `Known` for a ratified target with a readable ledger on the ratified
/// history, and also for a target that is determined not ratified (the text
/// then says so, evaluates no evidence, and the verdict is `Violation`).
/// `Undetermined` — never an empty or partial report — for an unreadable
/// store/spec/ledger, an inconsistent ledger, a spec with zero requirements,
/// or the history rule (module docs, "History") violated or undecidable
/// (incl. a legacy ratification without a recorded HEAD).
///
/// The text shows the ratification head with `clean` / `dirty`, the current
/// target HEAD, and per requirement the kind, head and `clean` / `dirty` of
/// each counted record.
#[track_caller]
pub fn report(target: &ResolvedTarget, state_dir: &Path) -> Determination<Report> {
    report_with(target, state_dir, crate::git::path_git)
}

/// [`report`] with an explicit git spawner (the delegated push-grant flow's
/// trusted git).
#[track_caller]
pub fn report_with(
    target: &ResolvedTarget,
    state_dir: &Path,
    mk: crate::git::GitCmd,
) -> Determination<Report> {
    if let Determination::Known(Observed::Unratified { reason }) =
        ratify::observe(target, state_dir)
    {
        let text = format!(
            "fde report: target {}\nratification: UNRATIFIED ({reason})\n\
             evidence: not evaluated (no ratified spec to judge it against)",
            target.root.display()
        );
        let verdict = Verdict::violation(format!(
            "report: not done: target {} is unratified ({reason})",
            target.root.display()
        ));
        return Determination::known(Report {
            text,
            verdict,
            stopped: None,
        });
    }
    let (spec, ev) = match evaluated(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let history = match check_history(target, &spec, &ev, mk) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let tree = |dirty: bool| if dirty { "dirty" } else { "clean" };
    let mut out = format!(
        "fde report: target {}\nratification: ratified spec {} (fingerprint {})\n\
         ratified at HEAD {} ({})\ncurrent HEAD: {}\nrequirements: {}\n",
        target.root.display(),
        spec.path.display(),
        spec.fingerprint,
        history.ratified,
        tree(history.ratified_dirty),
        history.current,
        ev.states.len()
    );
    // A delegated ratification states its grounds in one place: assumptions,
    // the verifier's findings, the rationale and the open items. When they
    // cannot be shown (stored verdict missing / altered) the whole report is
    // undetermined, never a report without the grounds.
    if let Some(d) = &spec.delegated {
        match crate::delegate::grounds(state_dir, &target.state_key, &spec.path, &spec.bytes, d) {
            Determination::Known(g) => {
                out.push_str(&g);
            }
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        }
    }
    if let Some(n) = &spec.change {
        let short = |f: &str| f.chars().take(8).collect::<String>();
        out.push_str(&format!(
            "against the previous ratification (spec fingerprint {}):\n",
            short(&n.from_fingerprint)
        ));
        let list = |label: &str, ids: Vec<&str>, out: &mut String| {
            if !ids.is_empty() {
                out.push_str(&format!("  {label}: {}\n", ids.join(", ")));
            }
        };
        list(
            "changed",
            n.changed.iter().map(String::as_str).collect(),
            &mut out,
        );
        list(
            "added",
            n.added.iter().map(String::as_str).collect(),
            &mut out,
        );
        list(
            "removed",
            n.removed.iter().map(String::as_str).collect(),
            &mut out,
        );
        for u in &n.undecided {
            out.push_str(&format!(
                "  changed (cannot decide whether {} is unchanged): {}\n",
                u.req, u.why
            ));
        }
    }
    // fde-t11 R2/R3: the smoke need is judged here, in the body every consumer
    // of the verdict shares; the requirement lines mark `smoke`.
    let smoke_policy = match super::smokegate::policy(state_dir, &target.state_key, &spec) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let smoke_missing = match super::smokegate::missing(&smoke_policy, &spec, &ev) {
        Determination::Known(m) => m,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let (smoke_ids, overrides) = match crate::kind::kinds_of(&spec.path, &spec.bytes) {
        Determination::Known(k) => (k.smokes, k.overrides),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    for ((id, st), recs) in ev.states.iter().zip(&ev.records) {
        let mut line = match st {
            ReqState::GreenAfterRed { cmds } => format!("  {id}: RED then GREEN (cmd {cmds:?})"),
            ReqState::Pass { cmds } => {
                format!("  {id}: PASS, already conforming (cmd {cmds:?})")
            }
            ReqState::GuardPass { cmds } => {
                format!("  {id}: PASS, 回帰ガード（PASS で完了）(cmd {cmds:?})")
            }
            ReqState::Unresolved { open } => {
                format!("  {id}: RED recorded, GREEN missing (cmd {open:?})")
            }
            ReqState::Unmeasured => format!("  {id}: no evidence recorded"),
            ReqState::Undetermined { why } => format!("  {id}: undetermined: {why}"),
        };
        if !recs.is_empty() {
            // `check_history` has refused every counted record without a
            // head or dirty flag, so both are present here.
            let at: Vec<String> = recs
                .iter()
                .map(|r| {
                    let origin = match &r.carried_from {
                        Some(_) => {
                            let fp = spec
                                .carried
                                .iter()
                                .find(|c| c.index == r.index)
                                .map(|c| c.fingerprint.chars().take(8).collect::<String>())
                                .unwrap_or_default();
                            format!(
                                " [carried over, EV-{}, recorded under ratification {fp}]",
                                r.index + 1
                            )
                        }
                        None => String::new(),
                    };
                    let os = r.os.as_deref().unwrap_or("unknown");
                    let from = r.imported.as_ref().map_or(String::new(), |o| {
                        format!(" [imported from {}, host {}]", o.os, o.hostname)
                    });
                    match (&r.head, r.dirty) {
                        (Some(h), Some(d)) => {
                            format!(
                                "{} at {h} ({}) os: {os}{from}{origin}",
                                r.kind.label(),
                                tree(d)
                            )
                        }
                        _ => format!("{} at unknown HEAD os: {os}{from}{origin}", r.kind.label()),
                    }
                })
                .collect();
            line.push_str(&format!("; records: {}", at.join(", ")));
        }
        if smoke_ids.contains_key(id) {
            line.push_str(" [smoke]");
        }
        if let Some(o) = overrides.get(id) {
            line.push_str(&format!(
                "\n    guard {id} is intentionally changed by {} (overridden_by); override_note: {}",
                o.by.join(", "),
                o.note
            ));
        }
        out.push_str(&line);
        out.push('\n');
    }
    if let Some(l) = smoke_policy.line {
        out.push_str(l);
        out.push('\n');
    }
    // A required smoke that is held (same judgment as `smokegate::missing`,
    // same current-epoch states) names the first GREEN smoke requirement in spec order.
    if smoke_policy.required && smoke_missing.is_none() {
        if let Some((id, _)) = ev.states.iter().find(|(id, st)| {
            smoke_ids.contains_key(id) && matches!(st, ReqState::GreenAfterRed { .. })
        }) {
            out.push_str(&format!("起動確認: 満たした ({id} の GREEN)\n"));
        }
    }
    let (not_red_green, env_line) = match super::envnote::missing_reasons(&spec, &ev) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let ids_where = |f: fn(&ReqState) -> bool| -> String {
        let ids: Vec<&str> = ev
            .states
            .iter()
            .filter(|(id, st)| {
                f(st)
                    && !env_line
                        .as_ref()
                        .is_some_and(|l| l.contains(&format!("{id} (declared")))
            })
            .map(|(id, _)| id.as_str())
            .collect();
        if ids.is_empty() {
            "(none)".to_owned()
        } else {
            ids.join(", ")
        }
    };
    out.push_str(&format!(
        "unresolved (RED without GREEN): {}\n",
        ids_where(|s| matches!(s, ReqState::Unresolved { .. }))
    ));
    out.push_str(&format!(
        "unmeasured (no evidence): {}\n",
        ids_where(|s| matches!(s, ReqState::Unmeasured))
    ));
    if let Some(l) = &env_line {
        out.push_str(l);
        out.push('\n');
    }
    let complete = ev.states.iter().filter(|(_, st)| st.complete()).count();
    out.push_str(&format!(
        "complete: {complete} of {} requirement(s)",
        ev.states.len()
    ));
    if ev.stale > 0 {
        out.push_str(&format!(
            "\nignored: {} record(s) from an earlier ratification (different spec fingerprint \
             or ratification HEAD)",
            ev.stale
        ));
    }
    let env_section = match crate::env_run::report_section(state_dir, &target.state_key) {
        Determination::Known(sec) => sec,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    out.push_str(&env_section);
    match read_ledger_judging(&ledger_path(target, state_dir)) {
        Determination::Known((l, _)) => {
            // fde-t22 R3: imported records are self-declared; say so, and name the
            // requirements that are complete only thanks to them.
            let mut total = 0usize;
            let mut per_req: Vec<(String, Vec<(String, String)>)> = Vec::new();
            for ((id, st), recs) in ev.states.iter().zip(ev.records.iter()) {
                let from: Vec<(String, String)> = recs
                    .iter()
                    .filter_map(|at| at.imported.as_ref())
                    .map(|o| (o.os.clone(), o.hostname.clone()))
                    .collect();
                total += from.len();
                if st.complete() && !from.is_empty() {
                    per_req.push((id.clone(), from));
                }
            }
            if let Some(s) = super::transfer::section(&per_req, total) {
                out.push('\n');
                out.push_str(&s);
            }
            out.push_str(&confinement_section(&l.records, env_section.is_empty()));
            // Piece 11: a counted GREEN that tdd's oracle confirmed names its task.
            for ((id, _), recs) in ev.states.iter().zip(ev.records.iter()) {
                for at in recs {
                    if let Some(t) = l.records.get(at.index).and_then(|r| r.tdd_task.as_deref()) {
                        out.push_str(&format!(
                            "\ntdd: {t} ({id}, {} #{})",
                            at.kind.label(),
                            at.index
                        ));
                    }
                }
            }
            // D-6: a counted record without an author cannot be checked for
            // "GREEN author != RED author"; say so per requirement.
            for ((id, _), recs) in ev.states.iter().zip(ev.records.iter()) {
                let unknown: Vec<String> = recs
                    .iter()
                    .filter(|at| at.kind != super::Kind::Pass)
                    .filter(|at| l.records.get(at.index).is_none_or(|r| r.author.is_none()))
                    .map(|at| format!("{} #{}", at.kind.label(), at.index))
                    .collect();
                if !unknown.is_empty() {
                    out.push_str(&format!(
                        "\nauthor: unknown for {id} ({}): author separation not checkable",
                        unknown.join(", ")
                    ));
                }
            }
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    // fde-a3: the regression baseline is judged inside the report, so every
    // consumer of the verdict (stop gate, push grant, deliver, postreview,
    // intake done) gets the same answer.
    let bl = super::baseline::section(target, state_dir, &spec, not_red_green.is_empty(), mk);
    out.push('\n');
    out.push_str(&bl.text);
    let baseline_finding = bl.finding;
    let verdict = if not_red_green.is_empty() {
        match &smoke_missing {
            None => Verdict::from_findings(Vec::new()),
            Some(s) => Verdict::violation(format!(
                "report: not done for {}: {s}",
                target.root.display()
            )),
        }
    } else {
        Verdict::violation(format!(
            "report: not done for {}: {} of {} requirement(s) are not verified RED then GREEN: {}",
            target.root.display(),
            not_red_green.len(),
            ev.states.len(),
            not_red_green.join("; ")
        ))
    };
    // Priority (spec A9): undetermined beats everything (exit 2); a regression
    // turns only a Clean report into Violation; an existing Violation stays.
    let verdict = match (baseline_finding, verdict) {
        (super::baseline::Finding::Undetermined(why), _) => {
            Verdict::undetermined(format!("report: regression baseline undetermined: {why}"))
        }
        (super::baseline::Finding::Regression(why), Verdict::Clean(_)) => Verdict::violation(why),
        (_, v) => v,
    };
    // fde-delegate-all R7: no final confirmation. A finished DELEGATED target
    // is complete; the human reviews afterwards and nothing waits on them.
    if spec.delegated.is_some() && matches!(verdict, Verdict::Clean(_)) {
        out.push_str(&format!("\n{POST_REVIEW_LINE}"));
    }
    let undetermined: Vec<(String, String)> = ev
        .states
        .iter()
        .filter_map(|(id, st)| match st {
            ReqState::Undetermined { why } => Some((id.clone(), why.clone())),
            _ => None,
        })
        .collect();
    // A legacy ratification (no recorded HEAD) has no epoch: no stopped entry
    // (and its report is undetermined above anyway).
    let stopped = match (
        &spec.delegated,
        crate::postreview::epoch_of(&spec.provenance),
    ) {
        (Some(d), Ok(epoch)) if !undetermined.is_empty() => Some(Stopped {
            fingerprint: spec.fingerprint.clone(),
            epoch,
            delegated: d.clone(),
            undetermined,
        }),
        _ => None,
    };
    Determination::known(Report {
        text: out,
        verdict,
        stopped,
    })
}

/// The `confinement` section of `fde report` (N5): counts of `outside` /
/// `undetected` / unknown (a record from a ledger before schema 3), each
/// `outside` record named, the integrity disclaimer when something wrote
/// outside, and always the scope of the detection. `undetected` and unknown
/// are never called inside the confinement.
pub(super) fn confinement_section(records: &[Record], no_env_disclaimer_yet: bool) -> String {
    use crate::sandbox_cfg::{Confinement, OUTSIDE_STATEMENT, SCOPE_STATEMENT};
    let of = |r: &Record| r.confinement.as_deref().and_then(Confinement::parse);
    let outside: Vec<&Record> = records
        .iter()
        .filter(|r| of(r) == Some(Confinement::Outside))
        .collect();
    let undetected = records
        .iter()
        .filter(|r| of(r) == Some(Confinement::Undetected))
        .count();
    let unknown = records.iter().filter(|r| of(r).is_none()).count();
    let mut s = format!(
        "\nconfinement: outside {}, undetected {undetected}, 不明 {unknown} (records without a \
         confinement field, written before schema 3)",
        outside.len()
    );
    for r in &outside {
        s.push_str(&format!(
            "\n  {OUTSIDE_STATEMENT}: {} {} `{}`",
            r.kind.label(),
            r.req,
            r.cmd
        ));
    }
    if !outside.is_empty() && no_env_disclaimer_yet {
        s.push_str(&format!("\n  {}", crate::env_run::DISCLAIMER));
    }
    s.push_str(&format!("\n  {SCOPE_STATEMENT}"));
    s
}
