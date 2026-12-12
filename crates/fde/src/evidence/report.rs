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
    /// Whether the report printed `最終確認: 済`: a delegated target, finished
    /// (`verdict` is `Clean`), whose `同意する` is recorded for this spec. The
    /// one computation both `fde report` and the gate's model-run
    /// `fde forget` use ([`final_confirmation_done`]).
    pub final_confirmed: bool,
    /// Why `最終確認: 済` is not shown (empty exactly when `final_confirmed`).
    pub not_confirmed_why: String,
}

/// The final confirmation of `target` (`最終確認: 済`): `Known(None)` only
/// when [`report`] is determined, finished and shows 済; `Known(Some(why))` is
/// a determined no with the reason (unratified, a requirement not RED then
/// GREEN, answer missing / stale / for another fingerprint, human-ratified
/// target); `Undetermined` when the report itself is undetermined. The gate's
/// model-run `fde forget` and the report's 済 line share this one value.
#[track_caller]
pub fn final_confirmation_done(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Determination<Option<String>> {
    match report(target, state_dir) {
        Determination::Known(r) => {
            Determination::known((!r.final_confirmed).then_some(r.not_confirmed_why))
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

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
            final_confirmed: false,
            not_confirmed_why: format!("the target is unratified ({reason})"),
        });
    }
    let (spec, ev) = match evaluated(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let history = match check_history(target, &spec, &ev) {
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
    for ((id, st), recs) in ev.states.iter().zip(&ev.records) {
        let mut line = match st {
            ReqState::GreenAfterRed { cmds } => format!("  {id}: RED then GREEN (cmd {cmds:?})"),
            ReqState::Pass { cmds } => {
                format!("  {id}: PASS, already conforming (cmd {cmds:?})")
            }
            ReqState::Unresolved { open } => {
                format!("  {id}: RED recorded, GREEN missing (cmd {open:?})")
            }
            ReqState::Unmeasured => format!("  {id}: no evidence recorded"),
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
                    match (&r.head, r.dirty) {
                        (Some(h), Some(d)) => {
                            format!("{} at {h} ({}){origin}", r.kind.label(), tree(d))
                        }
                        _ => format!("{} at unknown HEAD{origin}", r.kind.label()),
                    }
                })
                .collect();
            line.push_str(&format!("; records: {}", at.join(", ")));
        }
        out.push_str(&line);
        out.push('\n');
    }
    let ids_where = |f: fn(&ReqState) -> bool| -> String {
        let ids: Vec<&str> = ev
            .states
            .iter()
            .filter(|(_, st)| f(st))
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
    match read_ledger(&ledger_path(target, state_dir)) {
        Determination::Known(l) => {
            out.push_str(&confinement_section(&l.records, env_section.is_empty()))
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    let not_red_green: Vec<String> = ev
        .states
        .iter()
        .filter_map(|(id, st)| incomplete_reason(id, st))
        .collect();
    let verdict = if not_red_green.is_empty() {
        Verdict::from_findings(Vec::new())
    } else {
        Verdict::violation(format!(
            "report: not done for {}: {} of {} requirement(s) are not verified RED then GREEN: {}",
            target.root.display(),
            not_red_green.len(),
            ev.states.len(),
            not_red_green.join("; ")
        ))
    };
    // Ruling S6: a finished DELEGATED target still needs the human's final
    // confirmation. The `済` line appears only when the report is finished (an unfinished one
    // shows `待ち`, e.g. after a re-ratification voided the answer); a
    // human-ratified target has none. Exit status is unchanged: nothing in fde
    // blocks a merge or push before the answer (the SKILL withholds them);
    // only `fde deliver` refuses to write documents before it.
    let mut final_confirmed = false;
    let mut not_confirmed_why = String::from(
        "a human-ratified target has no final confirmation (only a delegated ratification does)",
    );
    if spec.delegated.is_some() {
        use crate::accept::{confirmation, Confirmation};
        match confirmation(state_dir, &target.state_key, &spec.fingerprint) {
            // An unfinished report never says the confirmation is done.
            Confirmation::Done if !not_red_green.is_empty() => {
                not_confirmed_why = format!(
                    "not every requirement is verified RED then GREEN: {}",
                    not_red_green.join("; ")
                );
            }
            Confirmation::Done => {
                final_confirmed = true;
                not_confirmed_why.clear();
                out.push_str(
                    "\n最終確認: 済 (同意する recorded for this spec, ratification and evidence)",
                );
            }
            Confirmation::Pending(why) => {
                not_confirmed_why = why.clone();
                out.push_str(&format!(
                    "\n最終確認: 待ち ({why}); ask the human with AskUserQuestion, a question \
                 carrying `[fde-accept:{}:{}]` and the option `{}`; merge, push or deliver \
                 only after the answer",
                    target.state_key,
                    spec.fingerprint,
                    crate::ask::ACCEPT_LABEL
                ))
            }
        }
    }
    Determination::known(Report {
        text: out,
        verdict,
        final_confirmed,
        not_confirmed_why,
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
