//! The pure decision core of the `fde stop-gate` P-driver predicate (ported from `flow stop-gate`).
//!
//! Every observation the gate makes of the world (driver registry, `backlog
//! driver status`, `backlog next`, `condukt state claims`, `condukt state
//! is-claimed`, `condukt circuit check`) is reached through the [`Probes`]
//! trait, so the decision below is a function of those observations alone and
//! is unit-tested with a fake.
//!
//! Each observation is an [`Obs`]: `Known(T)` or `Unknown(why)`. `Unknown` is
//! never folded into an empty/clean value here — it reaches [`Outcome::Undetermined`]
//! unless a *determined* allow (empty queue, circuit trip, ...) or a
//! determined block (known remaining work) already decides the stop.
//!
//! User ruling 2026-11-21: a /flow driver never stops until the problem is
//! solved; the only stop reason with work remaining is the condukt circuit
//! breaker; a session that is not a flow driver is never blocked.
//!
//! Backlog e1e8c632: the pending task `backlog next` returns is NOT this
//! driver's work when `condukt state is-claimed` positively reports its
//! hashkey held by a run other than `flow-<SESSION>` — the skill's claim-skip
//! gate forbids this session to take it, so blocking on it could never be
//! satisfied. Only that positive answer removes the task: no hashkey, an
//! unclaimed answer, a claim held by `flow-<SESSION>`, or an undetermined
//! lookup all keep it as remaining work (block). `backlog next` names only the
//! first pending task; tasks queued behind a task claimed elsewhere are not
//! examined, and the allow message says so.

/// One observation: seen, or could not be seen (with why).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Obs<T> {
    Known(T),
    Unknown(String),
}

/// What `backlog driver status` says about this session's registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Liveness {
    /// Listed under `drivers` (heartbeat within TTL).
    Live,
    /// Listed only under `stale`.
    Stale,
    /// Listed in neither.
    Absent,
}

/// The next pending backlog task (`backlog next`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: String,
    pub title: String,
    /// The task's condukt claim key (`hashkey` in `backlog next` output), when
    /// present. Without it the claim cannot be looked up, so the task stays
    /// remaining work.
    pub hashkey: Option<String>,
}

/// Who holds a task hashkey's condukt claim (`condukt state is-claimed`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Holder {
    /// Exit 1 with `"claimed": false`.
    Unclaimed,
    /// Exit 0, held by this run id (`holder_run`).
    Run(String),
}

/// `condukt circuit check` result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Circuit {
    Continue,
    /// Tripped, with the reason from its JSON.
    Trip(String),
}

/// The gate's answer before the bounded-undetermined rule is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Not a driver (or nothing to say): no stdout decision at all.
    AllowSilent,
    /// Determined allow with a visible `systemMessage`.
    Allow(String),
    /// Determined block: work remains and the circuit says continue.
    Block(String),
    /// Could not determine; each entry names what was unreadable.
    Undetermined(Vec<String>),
}

/// Access to the world, one call per observation.
pub trait Probes {
    fn liveness(&mut self, project: &str) -> Obs<Liveness>;
    fn next(&mut self, project: &str) -> Obs<Option<Task>>;
    /// Keys of claims held by this session's flow run (`run_id == flow-<S>`).
    fn claims(&mut self, project: &str) -> Obs<Vec<String>>;
    /// Holder of `hashkey`'s condukt task claim.
    fn holder(&mut self, project: &str, hashkey: &str) -> Obs<Holder>;
    fn circuit(&mut self, project: &str) -> Obs<Circuit>;
    /// The wants list (docs/specs/wants-list.md §4): wants not yet done/dropped.
    fn wants(&mut self, project: &str) -> Obs<WantsState>;
    /// Mux asks (docs/specs/fde-multiplex.md §4.1) whose status is `open`.
    fn open_asks(&mut self, project: &str) -> Obs<Vec<OpenAsk>>;
    /// Charter refill (user ruling 2026-12-28): `Err(reason)` = the empty-queue stop must be
    /// blocked until the refill from the charter was performed (see `crate::charter_refill`).
    fn refill(&mut self, project: &str, session: &str) -> Result<(), String>;
}

/// One parked ask awaiting a human answer (`~/.backlog/asks/<slug>/<id>.json`, status `open`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenAsk {
    pub id: String,
    pub question: String,
}

/// Wants-list work remaining (docs/specs/wants-list.md §4 stop-gate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WantsState {
    /// The store was read and holds no open want.
    None,
    /// `n` wants are neither done nor dropped.
    Remaining(usize),
}

/// The pending task after the claim-skip filter.
enum Pending {
    None,
    /// Remaining work; `note` says why a claim lookup did not exclude it.
    Work(Task, Option<String>),
    /// Positively held by another run: not this driver's work.
    Elsewhere(Task, String),
}

fn filter_pending<P: Probes>(
    session: &str,
    project: &str,
    task: Option<Task>,
    probes: &mut P,
) -> Pending {
    let Some(t) = task else {
        return Pending::None;
    };
    let Some(hk) = t.hashkey.clone() else {
        return Pending::Work(
            t,
            Some("it carries no hashkey, so its condukt claim could not be looked up".into()),
        );
    };
    let own = format!("flow-{session}");
    match probes.holder(project, &hk) {
        Obs::Known(Holder::Run(r)) if r != own => Pending::Elsewhere(t, r),
        Obs::Known(_) => Pending::Work(t, None),
        Obs::Unknown(why) => Pending::Work(
            t,
            Some(format!(
                "its condukt claim could not be determined (`condukt state is-claimed \
                 --hashkey {hk}`: {why}), so it is not excluded as another session's task"
            )),
        ),
    }
}

/// Decide one registered project for `session`.
pub fn decide_project<P: Probes>(session: &str, project: &str, probes: &mut P) -> Outcome {
    match probes.liveness(project) {
        Obs::Unknown(why) => {
            return Outcome::Undetermined(vec![format!(
                "driver liveness (`backlog driver status --project {project}`): {why}"
            )])
        }
        Obs::Known(Liveness::Absent) => return Outcome::AllowSilent,
        // A STALE registration of the stopping session is still this session's: staleness reaps
        // dead sessions, and a session that is stopping is alive (user 2026-12-20:
        // 「明示的にとめてもらわない限りとまらなくていい」). It is judged exactly like a live one;
        // with no work left the stop is allowed below, as for a live driver.
        Obs::Known(Liveness::Stale | Liveness::Live) => {}
    }

    let next = probes.next(project);
    let claims = probes.claims(project);
    let mut unknown = Vec::new();
    let pending = match &next {
        Obs::Known(t) => t.clone(),
        Obs::Unknown(why) => {
            unknown.push(format!(
                "pending backlog task (`backlog next --project {project}`): {why}"
            ));
            None
        }
    };
    let held = match &claims {
        Obs::Known(c) => c.clone(),
        Obs::Unknown(why) => {
            unknown.push(format!("held flow claims (`condukt state claims`): {why}"));
            Vec::new()
        }
    };
    let (pending, note, elsewhere) = match filter_pending(session, project, pending, probes) {
        Pending::None => (None, None, None),
        Pending::Work(t, note) => (Some(t), note, None),
        Pending::Elsewhere(t, run) => (None, None, Some((t, run))),
    };
    // Wants (spec §4/§8-3): remaining wants are work; an unreadable store is an EXPLICIT block,
    // never the UNCHECKED-allow `unknown` path.
    let mut wants_note: Vec<String> = Vec::new();
    let mut wants_unknown = false;
    match probes.wants(project) {
        Obs::Known(WantsState::None) => {}
        Obs::Known(WantsState::Remaining(n)) => wants_note.push(format!(
            "{n} want(s) remain in the wants list: see `backlog want list --project {project}`; \
             run `backlog want promote --next` and follow the /fde:loop wants step \
             (specify -> RED test -> ready -> promote); to release the loop, run `backlog driver unregister`"
        )),
        Obs::Unknown(why) => {
            wants_unknown = true;
            wants_note.push(format!(
                "the wants list could not be read (`backlog want list --project {project}`): {why}; \
                 an unreadable wants list is treated as work remaining"
            ));
        }
    }
    // Open mux asks (docs/specs/fde-multiplex.md §6): parked tasks are not pending, so with no
    // other work the driver ends and reports them (§10 ruling 2). An unreadable ask store is an
    // EXPLICIT block (like wants), never the UNCHECKED-allow path.
    let mut open_asks: Vec<OpenAsk> = Vec::new();
    match probes.open_asks(project) {
        Obs::Known(a) => open_asks = a,
        Obs::Unknown(why) => {
            wants_unknown = true;
            wants_note.push(format!(
                "the mux ask store could not be read (`~/.backlog/asks`): {why}; \
                 an unreadable ask store is treated as work remaining"
            ));
        }
    }
    let work_known = pending.is_some() || !held.is_empty() || !wants_note.is_empty();
    if unknown.is_empty() && !work_known && !open_asks.is_empty() {
        let list = open_asks
            .iter()
            .map(|a| format!("- {}: {}", a.id, a.question))
            .collect::<Vec<_>>()
            .join("\n");
        let mut msg = format!(
            "fde stop-gate (P-driver): no work remains for {project} except {} open question(s) \
             awaiting a human answer (parked mux asks); this stop is allowed. Report them and run \
             `backlog driver unregister`; after a human answers, restart /fde:loop to resume:\n{list}",
            open_asks.len()
        );
        if let Some((t, run)) = elsewhere {
            msg.push_str(&format!(
                "\nAlso: pending task {} ({}) is held by another session's run {run}.",
                t.id, t.title
            ));
        }
        return Outcome::Allow(msg);
    }
    if unknown.is_empty() && !work_known {
        if let Some((t, run)) = elsewhere {
            return Outcome::Allow(format!(
                "fde stop-gate (P-driver): the pending backlog task `backlog next` returns for {project}, \
                 {} \"{}\", is claimed by condukt run {run} (not this session's run \
                 flow-{session}), so per the /flow claim-skip gate it is not this driver's work, \
                 and this session holds no flow claims: this stop is allowed. `backlog next` \
                 names only the first pending task, so tasks queued behind it were NOT examined \
                 by this gate. If none remain, run /flow Step 4 (`backlog driver unregister`) \
                 so the driver registration does not linger.",
                t.id, t.title
            ));
        }
        if let Err(why) = probes.refill(project, session) {
            return Outcome::Block(format!(
                "fde stop-gate (P-driver): the backlog queue for {project} is empty, but the charter \
                 refill step has not been completed, so this stop is BLOCKED: {why}."
            ));
        }
        return Outcome::Allow(format!(
            "fde stop-gate (P-driver): the backlog queue for {project} is empty and this session holds no \
             flow claims, so this stop is allowed. Run /flow Step 4 now \
             (`backlog driver unregister`) so the driver registration does not linger."
        ));
    }

    match probes.circuit(project) {
        Obs::Known(Circuit::Trip(reason)) => Outcome::Allow(format!(
            "fde stop-gate (P-driver): the condukt circuit breaker TRIPPED (reason: {reason}) for run \
             flow-{session}, so this stop is allowed even though work may remain in {project}. \
             Run /flow Step 4 (`backlog driver unregister`) and report the trip."
        )),
        Obs::Unknown(_) if wants_unknown => Outcome::Block(work_reason(
            session,
            project,
            pending.as_ref(),
            note.as_deref(),
            &held,
            &wants_note,
        )),
        Obs::Unknown(why) => {
            unknown.push(format!(
                "circuit breaker (`condukt circuit check --run flow-{session}`): {why}"
            ));
            Outcome::Undetermined(unknown)
        }
        Obs::Known(Circuit::Continue) if work_known => Outcome::Block(work_reason(
            session,
            project,
            pending.as_ref(),
            note.as_deref(),
            &held,
            &wants_note,
        )),
        Obs::Known(Circuit::Continue) => Outcome::Undetermined(unknown),
    }
}

fn work_reason(
    session: &str,
    project: &str,
    pending: Option<&Task>,
    note: Option<&str>,
    held: &[String],
    wants: &[String],
) -> String {
    let mut why = Vec::new();
    why.extend(wants.iter().cloned());
    if let Some(t) = pending {
        match note {
            Some(n) => why.push(format!(
                "pending backlog task {} \"{}\" ({n})",
                t.id, t.title
            )),
            None => why.push(format!("pending backlog task {} \"{}\"", t.id, t.title)),
        }
    }
    if !held.is_empty() {
        why.push(format!(
            "{} claim(s) held by run flow-{session} ({})",
            held.len(),
            held.join(", ")
        ));
    }
    format!(
        "fde stop-gate (P-driver): this session is a live /flow driver for {project} and work remains: {}. \
         The condukt circuit breaker says continue, so this stop is BLOCKED. Continue /flow \
         Step 3: `backlog next --claim`, run condukt on it, sink the result with `backlog done` \
         / `backlog fail`, then release the task — and repeat. Stopping is allowed only when \
         the queue is empty, when the circuit breaker trips, or after Step 4 \
         (`backlog driver unregister`).",
        why.join("; ")
    )
}

/// Combine per-project outcomes: Block > Undetermined > Allow > AllowSilent.
/// Messages of the same rank are joined.
pub fn combine(outcomes: Vec<Outcome>) -> Outcome {
    let mut blocks = Vec::new();
    let mut unknown = Vec::new();
    let mut allows = Vec::new();
    for o in outcomes {
        match o {
            Outcome::Block(r) => blocks.push(r),
            Outcome::Undetermined(u) => unknown.extend(u),
            Outcome::Allow(m) => allows.push(m),
            Outcome::AllowSilent => {}
        }
    }
    if !blocks.is_empty() {
        Outcome::Block(blocks.join("\n"))
    } else if !unknown.is_empty() {
        Outcome::Undetermined(unknown)
    } else if !allows.is_empty() {
        Outcome::Allow(allows.join("\n"))
    } else {
        Outcome::AllowSilent
    }
}

/// The visible allow for an undeterminable P-driver (flow's 2026-12-08 ruling
/// F2: an undeterminable gate does not block, but it is never silent).
pub fn unchecked_message(reasons: &[String]) -> String {
    let what = reasons.join("; ");
    format!(
        "fde stop-gate (P-driver): could not determine whether this /flow driver session may \
         stop ({what}); this stop is allowed UNCHECKED (user ruling 2026-12-08: an \
         undeterminable gate does not block). Treat it as not verified by the driver predicate."
    )
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Fake {
        live: Option<Obs<Liveness>>,
        next: Option<Obs<Option<Task>>>,
        claims: Option<Obs<Vec<String>>>,
        holder: Option<Obs<Holder>>,
        circuit: Option<Obs<Circuit>>,
        calls: Vec<&'static str>,
    }

    impl Probes for Fake {
        fn liveness(&mut self, _: &str) -> Obs<Liveness> {
            self.calls.push("liveness");
            self.live.clone().unwrap_or(Obs::Unknown("unset".into()))
        }
        fn next(&mut self, _: &str) -> Obs<Option<Task>> {
            self.calls.push("next");
            self.next.clone().unwrap_or(Obs::Unknown("unset".into()))
        }
        fn claims(&mut self, _: &str) -> Obs<Vec<String>> {
            self.calls.push("claims");
            self.claims.clone().unwrap_or(Obs::Unknown("unset".into()))
        }
        fn holder(&mut self, _: &str, _: &str) -> Obs<Holder> {
            self.calls.push("holder");
            self.holder.clone().unwrap_or(Obs::Unknown("unset".into()))
        }
        fn circuit(&mut self, _: &str) -> Obs<Circuit> {
            self.calls.push("circuit");
            self.circuit.clone().unwrap_or(Obs::Unknown("unset".into()))
        }
        fn wants(&mut self, _: &str) -> Obs<WantsState> {
            Obs::Known(WantsState::None)
        }
        fn refill(&mut self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn open_asks(&mut self, _: &str) -> Obs<Vec<OpenAsk>> {
            Obs::Known(vec![])
        }
    }

    fn task() -> Option<Task> {
        Some(Task {
            id: "t1".into(),
            title: "do it".into(),
            hashkey: Some("hk1".into()),
        })
    }

    fn live(next: Obs<Option<Task>>, claims: Obs<Vec<String>>, circuit: Obs<Circuit>) -> Fake {
        Fake {
            live: Some(Obs::Known(Liveness::Live)),
            next: Some(next),
            claims: Some(claims),
            holder: Some(Obs::Known(Holder::Unclaimed)),
            circuit: Some(circuit),
            ..Fake::default()
        }
    }

    #[test]
    fn absent_registration_is_silent_and_probes_nothing_else() {
        let mut f = Fake {
            live: Some(Obs::Known(Liveness::Absent)),
            ..Fake::default()
        };
        assert_eq!(decide_project("s", "/p", &mut f), Outcome::AllowSilent);
        assert_eq!(f.calls, vec!["liveness"]);
    }

    // 2026-12-20 ruling: the stopping session is alive by definition, so a
    // STALE self-registration with remaining work must still block.
    fn stale(next: Obs<Option<Task>>, claims: Obs<Vec<String>>) -> Fake {
        Fake {
            live: Some(Obs::Known(Liveness::Stale)),
            next: Some(next),
            claims: Some(claims),
            holder: Some(Obs::Known(Holder::Unclaimed)),
            circuit: Some(Obs::Known(Circuit::Continue)),
            ..Fake::default()
        }
    }

    #[test]
    fn stale_registration_with_next_task_blocks() {
        let mut f = stale(Obs::Known(task()), Obs::Known(vec![]));
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn stale_registration_with_claims_blocks() {
        let mut f = stale(Obs::Known(None), Obs::Known(vec!["t9".into()]));
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn stale_registration_without_work_does_not_block() {
        let mut f = stale(Obs::Known(None), Obs::Known(vec![]));
        let o = decide_project("s", "/p", &mut f);
        assert!(!matches!(o, Outcome::Block(_)), "got {o:?}");
        assert!(matches!(o, Outcome::Allow(_)), "got {o:?}");
    }

    #[test]
    fn liveness_unknown_is_undetermined() {
        let mut f = Fake::default();
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Undetermined(_)
        ));
    }

    #[test]
    fn empty_queue_allows_without_circuit() {
        let mut f = live(
            Obs::Known(None),
            Obs::Known(vec![]),
            Obs::Known(Circuit::Continue),
        );
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Allow(m) if m.contains("unregister")));
        assert!(!f.calls.contains(&"circuit"));
    }

    #[test]
    fn pending_task_and_continue_blocks_naming_task() {
        let mut f = live(
            Obs::Known(task()),
            Obs::Known(vec![]),
            Obs::Known(Circuit::Continue),
        );
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(&o, Outcome::Block(r) if r.contains("t1") && r.contains("circuit")));
    }

    #[test]
    fn held_claim_alone_blocks() {
        let mut f = live(
            Obs::Known(None),
            Obs::Known(vec!["hk".into()]),
            Obs::Known(Circuit::Continue),
        );
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Block(r) if r.contains("hk")
        ));
    }

    #[test]
    fn known_work_with_unknown_claims_still_blocks_determined() {
        let mut f = live(
            Obs::Known(task()),
            Obs::Unknown("x".into()),
            Obs::Known(Circuit::Continue),
        );
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Block(_)
        ));
    }

    #[test]
    fn trip_allows_even_with_work() {
        let mut f = live(
            Obs::Known(task()),
            Obs::Known(vec![]),
            Obs::Known(Circuit::Trip("failure_streak".into())),
        );
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Allow(m) if m.contains("failure_streak") && m.contains("circuit")
        ));
    }

    #[test]
    fn trip_allows_even_when_work_unknown() {
        let mut f = live(
            Obs::Unknown("x".into()),
            Obs::Known(vec![]),
            Obs::Known(Circuit::Trip("r".into())),
        );
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Allow(_)
        ));
    }

    #[test]
    fn unknown_work_and_continue_is_undetermined() {
        let mut f = live(
            Obs::Unknown("next broke".into()),
            Obs::Known(vec![]),
            Obs::Known(Circuit::Continue),
        );
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Undetermined(u) if u.iter().any(|s| s.contains("next broke"))
        ));
    }

    #[test]
    fn circuit_unknown_with_work_is_undetermined() {
        let mut f = live(
            Obs::Known(task()),
            Obs::Known(vec![]),
            Obs::Unknown("c".into()),
        );
        assert!(matches!(
            decide_project("s", "/p", &mut f),
            Outcome::Undetermined(_)
        ));
    }

    #[test]
    fn combine_precedence() {
        assert!(matches!(
            combine(vec![Outcome::Allow("a".into()), Outcome::Block("b".into())]),
            Outcome::Block(_)
        ));
        assert!(matches!(
            combine(vec![
                Outcome::Allow("a".into()),
                Outcome::Undetermined(vec!["u".into()])
            ]),
            Outcome::Undetermined(_)
        ));
        assert_eq!(combine(vec![]), Outcome::AllowSilent);
    }

    #[test]
    fn unchecked_message_says_unchecked_and_names_reasons() {
        let m = unchecked_message(&["x".into(), "y".into()]);
        assert!(m.contains("UNCHECKED") && m.contains("could not determine"));
        assert!(m.contains("x; y"));
    }
}

// RED (docs/specs/wants-list.md §4 "stop-gate", §6 tests 14-16, §8): the wants
// list is part of "work remaining". The seam named by the spec is
// `Probes::wants(&mut self, project) -> Obs<WantsState>` with
// `WantsState::{None, Remaining(n)}`; neither exists yet, so this module does
// not compile until it does.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod wants_tests {
    use super::*;

    struct WFake {
        wants: Obs<WantsState>,
    }

    impl Probes for WFake {
        fn liveness(&mut self, _: &str) -> Obs<Liveness> {
            Obs::Known(Liveness::Live)
        }
        fn next(&mut self, _: &str) -> Obs<Option<Task>> {
            Obs::Known(None)
        }
        fn claims(&mut self, _: &str) -> Obs<Vec<String>> {
            Obs::Known(vec![])
        }
        fn holder(&mut self, _: &str, _: &str) -> Obs<Holder> {
            Obs::Known(Holder::Unclaimed)
        }
        fn circuit(&mut self, _: &str) -> Obs<Circuit> {
            Obs::Known(Circuit::Continue)
        }
        fn wants(&mut self, _: &str) -> Obs<WantsState> {
            self.wants.clone()
        }
        fn refill(&mut self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn open_asks(&mut self, _: &str) -> Obs<Vec<OpenAsk>> {
            Obs::Known(vec![])
        }
    }

    #[test]
    fn stop_gate_blocks_when_wants_remain() {
        let mut f = WFake {
            wants: Obs::Known(WantsState::Remaining(2)),
        };
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn stop_gate_blocks_when_wants_unknown() {
        let mut f = WFake {
            wants: Obs::Unknown("wants.toml unreadable".into()),
        };
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn stop_gate_allows_when_issues_and_wants_empty() {
        let mut f = WFake {
            wants: Obs::Known(WantsState::None),
        };
        let o = decide_project("s", "/p", &mut f);
        assert!(
            matches!(o, Outcome::Allow(ref m) if m.contains("unregister")),
            "got {o:?}"
        );
    }
}

// docs/specs/fde-multiplex.md §6 / §8 T4 / §10 (RED). Seam the implementation must add (tests are
// written against it; this module does not compile until it exists):
//   pub struct OpenAsk { pub id: String, pub question: String }   // an `open` ask-store record
//   Probes::open_asks(&mut self, project: &str) -> Obs<Vec<OpenAsk>>   // required trait method
// Tasks parked with an open ask are not returned by `backlog next` (spec §4.1), so they are not
// "pending": the fakes below model that with `next = None`.
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod open_ask_tests {
    use super::*;

    struct AFake {
        next: Obs<Option<Task>>,
        claims: Obs<Vec<String>>,
        wants: Obs<WantsState>,
        asks: Obs<Vec<OpenAsk>>,
    }

    impl AFake {
        fn idle(asks: Obs<Vec<OpenAsk>>) -> AFake {
            AFake {
                next: Obs::Known(None),
                claims: Obs::Known(vec![]),
                wants: Obs::Known(WantsState::None),
                asks,
            }
        }
    }

    impl Probes for AFake {
        fn liveness(&mut self, _: &str) -> Obs<Liveness> {
            Obs::Known(Liveness::Live)
        }
        fn next(&mut self, _: &str) -> Obs<Option<Task>> {
            self.next.clone()
        }
        fn claims(&mut self, _: &str) -> Obs<Vec<String>> {
            self.claims.clone()
        }
        fn holder(&mut self, _: &str, _: &str) -> Obs<Holder> {
            Obs::Known(Holder::Unclaimed)
        }
        fn circuit(&mut self, _: &str) -> Obs<Circuit> {
            Obs::Known(Circuit::Continue)
        }
        fn wants(&mut self, _: &str) -> Obs<WantsState> {
            self.wants.clone()
        }
        fn refill(&mut self, _: &str, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn open_asks(&mut self, _: &str) -> Obs<Vec<OpenAsk>> {
            self.asks.clone()
        }
    }

    fn ask(id: &str, q: &str) -> OpenAsk {
        OpenAsk {
            id: id.into(),
            question: q.into(),
        }
    }

    fn pending() -> Obs<Option<Task>> {
        Obs::Known(Some(Task {
            id: "t-pending".into(),
            title: "still to do".into(),
            hashkey: None,
        }))
    }

    #[test]
    fn open_ask_only_allows_and_quotes_id_and_question() {
        let mut f = AFake::idle(Obs::Known(vec![ask(
            "t1-1700000000",
            "どちらの方式にしますか?",
        )]));
        let o = decide_project("s", "/p", &mut f);
        assert!(
            matches!(o, Outcome::Allow(ref m)
                if m.contains("t1-1700000000") && m.contains("どちらの方式にしますか?")),
            "got {o:?}"
        );
    }

    #[test]
    fn open_ask_allow_quotes_every_open_ask() {
        let mut f = AFake::idle(Obs::Known(vec![ask("a-1", "Q-one"), ask("b-2", "Q-two")]));
        let o = decide_project("s", "/p", &mut f);
        assert!(
            matches!(o, Outcome::Allow(ref m)
                if m.contains("a-1") && m.contains("Q-one") && m.contains("b-2") && m.contains("Q-two")),
            "got {o:?}"
        );
    }

    #[test]
    fn unreadable_ask_store_blocks() {
        let mut f = AFake::idle(Obs::Unknown("asks dir unreadable".into()));
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn unreadable_ask_store_blocks_even_with_nothing_else_pending() {
        // not folded into the UNCHECKED-allow `Undetermined` path: an explicit block
        let mut f = AFake::idle(Obs::Unknown("x".into()));
        let o = decide_project("s", "/p", &mut f);
        assert!(
            !matches!(o, Outcome::Undetermined(_) | Outcome::Allow(_)),
            "got {o:?}"
        );
    }

    #[test]
    fn no_open_asks_keeps_existing_allow() {
        let mut f = AFake::idle(Obs::Known(vec![]));
        let o = decide_project("s", "/p", &mut f);
        assert!(
            matches!(o, Outcome::Allow(ref m) if m.contains("unregister")),
            "got {o:?}"
        );
    }

    #[test]
    fn pending_task_with_open_asks_still_blocks() {
        let mut f = AFake::idle(Obs::Known(vec![ask("a-1", "Q")]));
        f.next = pending();
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn held_claim_with_open_asks_still_blocks() {
        let mut f = AFake::idle(Obs::Known(vec![ask("a-1", "Q")]));
        f.claims = Obs::Known(vec!["k1".into()]);
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }

    #[test]
    fn wants_remaining_with_open_asks_still_blocks() {
        let mut f = AFake::idle(Obs::Known(vec![ask("a-1", "Q")]));
        f.wants = Obs::Known(WantsState::Remaining(1));
        let o = decide_project("s", "/p", &mut f);
        assert!(matches!(o, Outcome::Block(_)), "got {o:?}");
    }
}
