pub use backlog::status::Status;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

/// The task status vocabulary — the single source of truth shared by the store
/// (which sets these on add/done/fail/restore), the `--status` filter help, and
/// the CLI's validation of a user-supplied filter. A task moves
/// `pending → done` (done), `pending → failed` (fail) or `pending|failed →
/// cancelled` (`cancel --reason`, a recorded discard; abandoned, see
/// [`STATUS_CANCELLED`]); a deferred task is restored to `pending` once its
/// `defer_until` elapses. `done` and `cancelled` are terminal. `pending|failed
/// → ruled-deferred` was written by the ABOLISHED `defer --ruling` (backlog
/// b3f5e3af; abolished by user ruling 2026-11-13): legacy rows are parsed and
/// leave by `recheck` (-> pending or auto-cancelled), `cancel` or `done`. NB: `backlog`
/// has no `open` status — that vocabulary belongs to `hypothesis` (open/
/// validated/rejected), a different binary.
pub const STATUS_PENDING: Status = Status::Pending;
pub const STATUS_DONE: Status = Status::Done;
pub const STATUS_FAILED: Status = Status::Failed;
/// Terminal "decided not to do it" (backlog d8d25af9) — work that is over
/// WITHOUT having been finished: a duplicate folded into its canonical ticket,
/// a plan that was dropped, a question a later measurement already answered.
/// Unlike `done` it does not claim the work was completed, and unlike `failed`
/// it is never requeued. Terminal ([`crate::store::is_terminal_status`]), so a
/// cancelled row lives in the done file and can never be reopened, and it is
/// what makes a mirrored issue close as GitHub's `not planned` rather than
/// `completed`.
///
/// **This value was once missing from [`STATUSES`] while the store already
/// carried it.** Measured 2026-08-14 (577 tasks): 6 such records existed —
/// written before the current validation, or by hand — and
/// `edit --status cancelled` was rejected outright:
///
/// ```text
/// $ backlog edit 5df88c1d --status cancelled
/// Error: warning: unknown status 'cancelled'; valid values are pending | done | failed
/// ```
///
/// That split the vocabulary this module claims to be the single source of
/// truth for, and it had a consequence beyond tidiness: the `NotPlanned` arm of
/// [`crate::store::sync_plan`] was reachable only from a hand-edited store, so
/// no supported path could exercise it and the arm was never once observed in
/// production. Admitting the value to [`STATUSES`] is the resolution of backlog
/// `0dafa254`; the supported writer is `backlog cancel ID --reason R`, which
/// records the discard as a closure (close-evidence then also refuses
/// `edit --status cancelled`, this time on purpose and naming `cancel`).
///
/// `claimed` is deliberately NOT added alongside it: that one is derived from
/// the untracked claim ledger for display and is never persisted as a task's
/// status, so listing it in [`STATUSES`] would make `--status claimed`
/// *settable*, which is a different and wrong thing from being filterable. It
/// lives in [`FILTER_STATUSES`] instead.
pub const STATUS_CANCELLED: Status = Status::Cancelled;

/// The core STORED lifecycle statuses, in lifecycle order. `stored_status_error`
/// rejects any `edit --status` value outside this list (so the derived
/// `claimed` is never persisted), and on top of that the close-evidence rule
/// in `backlog edit` (`crate::edit_repro`) admits only `pending` / `failed`: `done` / `cancelled`
/// need a recorded closure (`backlog done` with evidence, or `backlog cancel`).
pub const STATUSES: [Status; 4] = [STATUS_PENDING, STATUS_DONE, STATUS_FAILED, STATUS_CANCELLED];

/// Every status value a `--status` FILTER may name: the stored
/// [`STATUSES`], then the DERIVED `claimed` (a pending/failed row holding a
/// live claim-ledger lease, see `store::STATUS_CLAIMED`; filterable but never
/// stored, backlog 0dafa254). A filter naming any of these must not warn; a
/// filter naming anything else (any string that is not a [`Status`]) must.
/// `ruled-deferred` (backlog b3f5e3af) is filterable too; it is stored but NOT
/// in [`STATUSES`] because `edit --status` must never set it — and nothing
/// writes it any more (`backlog defer` is abolished, user ruling 2026-11-13).
pub const FILTER_STATUSES: [Status; 6] = Status::ALL;

/// How a task reached a terminal status, recorded as `[task.closure]`.
///
/// The on-disk shape is fixed by the close-evidence spec and re-checked at
/// commit time by `scripts/check-closure-evidence.py`, so field names here
/// must not drift: `reason`, `duplicate_of`, `doc_only_commit`, and the
/// sub-tables `green`, `red`, plus `discard_reason`. Exactly one
/// route is filled:
///   - `green` + `red`: an executed committed test, GREEN at `green.rev`
///     (reason fixed / already-fixed / obsolete). `red` holds the claimed
///     pre-fix `red.rev`; since user ruling 2026-11-08 it is NOT executed
///     (`red.executed = false`), while legacy rows record an observed
///     behavioural RED (see [`RedRun`]);
///   - `doc_only_commit`: an ancestor commit touching doc paths only;
///   - `duplicate_of`: the canonical task id;
///   - `discard_reason` (with `reason = "discard"`): `backlog cancel ID
///     --reason R` throwing away an item nothing demonstrates (user ruling
///     2026-10-03: 「証明できないのであれば、そもそも問題ではない。…捨てる」).
///     A discard is valid ONLY for `cancelled` — it claims nothing was fixed,
///     so it is never evidence for `done` and never a duplicate anchor
///     ([`Closure::has_evidence`] stays false for it).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Closure {
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_only_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub green: Option<GreenRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub red: Option<RedRun>,
    /// Why an unproven item was discarded (`backlog cancel`). Set only with
    /// `reason = "discard"` on a `cancelled` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discard_reason: Option<String>,
}

impl Closure {
    /// True when this closure carries one of the three evidence routes. A
    /// `closure` table with none of them (hand-written, or truncated) is not
    /// evidence, so it is not a valid duplicate anchor either. A discard
    /// (`discard_reason`) is deliberately NOT one of them: it records that
    /// nothing was demonstrated, so it can never justify `done`.
    pub fn has_evidence(&self) -> bool {
        (self.green.is_some() && self.red.is_some())
            || self.doc_only_commit.is_some()
            || self.duplicate_of.is_some()
    }
}

/// The GREEN run of an F2P close: the committed test, executed at `rev`
/// (the full 40-hex HEAD the working tree was clean at), exited 0 and reported
/// at least one passing test.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GreenRun {
    pub runner: String,
    pub cmd: String,
    pub exit: i32,
    pub passed: u64,
    pub rev: String,
    pub observed_at: i64,
    pub output_digest: String,
    pub excerpt: String,
}

/// `RedRun::kind` of a close whose RED was claimed but not executed.
pub const RED_KIND_NOT_EXECUTED: &str = "not-executed";

/// The red side of a `done --test` close. Two shapes exist on disk:
///
///   * CURRENT (user ruling 2026-11-08: 「backlog doneのRED実行はそもそも全面
///     廃止でいい」): `done` never runs the test at `rev`. `rev` is the
///     caller's claimed pre-fix revision (resolved to a full commit and checked
///     to be an ancestor of HEAD, nothing more), `executed = false`,
///     `kind = "not-executed"`, a `note` quoting the ruling, and NO `exit`.
///     This is a claim, never a verified RED ([`RedRun::was_executed`] is
///     false).
///   * LEGACY (closures written before the ruling): the command was run at
///     `rev` (a detached temp worktree with HEAD's test files overlaid) and
///     exited non-zero with a BEHAVIOURAL failure: `exit`, `kind =
///     "behavioural"`, optionally `overlay`, and no `executed` key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RedRun {
    pub rev: String,
    /// The observed exit of an executed RED. Absent when RED was not run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<i32>,
    pub kind: String,
    /// Legacy only: the HEAD test files overlaid onto `rev` when the removed
    /// `done --red-overlay` narrowed the overlay. Never written any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay: Option<Vec<String>>,
    /// `Some(false)`: the RED was NOT executed (current `done`). Absent on
    /// legacy rows, whose `exit`/`kind` record an executed RED.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executed: Option<bool>,
    /// Why the RED was not executed (the ruling), set with `executed = false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

impl RedRun {
    /// True only for a legacy row that records an OBSERVED behavioural RED.
    /// Anything else — `executed = false`, a missing `exit`, a zero `exit`, a
    /// kind other than `behavioural` — is not a verified RED (restrictive
    /// default, CLAUDE.md §3).
    pub fn was_executed(&self) -> bool {
        self.executed != Some(false)
            && matches!(self.exit, Some(e) if e != 0)
            && self.kind == "behavioural"
    }
}

/// Outcomes of a finding's repro test (`add --repro-test` / `confirm`).
pub const REPRO_REPRODUCED: &str = "reproduced";
pub const REPRO_NOT_REPRODUCED: &str = "not-reproduced";
pub const REPRO_UNDETERMINED: &str = "undetermined";

/// The latest repro attempt for a finding, recorded as `[task.repro]`.
/// `outcome` is one of [`REPRO_REPRODUCED`] / [`REPRO_NOT_REPRODUCED`] /
/// [`REPRO_UNDETERMINED`]; `detail` names why (the cause, for undetermined).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Repro {
    pub outcome: String,
    pub cmd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    pub observed_at: i64,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub project: String,
    /// True when `project` above is a FALLBACK GUESS rather than a resolved
    /// identity: the write that created this task named a location that really
    /// exists but whose canonical project identity could not be determined (a
    /// dangling worktree `.git` link, an unreadable gitfile, a path whose very
    /// existence could not be checked), so
    /// `store::canonicalize_project_with_marker` substituted the plain
    /// git-toplevel label instead of blocking the write.
    ///
    /// NOT set for a path that is definitively ABSENT on this machine (a
    /// cross-machine label such as `C:/Users/.../harness`, or another
    /// checkout's path): nothing was guessed there — the caller's explicit
    /// label was adopted verbatim and every checkout normalizes it the same
    /// way, so it cannot go missing the way a guess can. See
    /// `store::canonicalize_project_with_marker`'s doc comment.
    ///
    /// It exists because the degrade is otherwise invisible: a guessed label is
    /// byte-identical in shape to a resolved one, so another checkout's default
    /// (project-filtered) `list` would drop the task with no diagnostic —
    /// "cannot determine" collapsing into "nothing here" (CLAUDE.md §3).
    /// `store::list` therefore keeps a task with this flag set even when its
    /// `project` does not match the filter, and `main.rs` renders it marked
    /// `unresolved`.
    ///
    /// Absent in tasks.toml files written before this field existed;
    /// `#[serde(default)]` loads those as `false`. `false` is the correct
    /// default here even though this repo normally defaults to the restrictive
    /// side: the absent field means "the writing binary never recorded either
    /// way", and treating every pre-existing task as a guess would flag the
    /// whole store and leave the marker carrying no signal at all.
    #[serde(default)]
    pub project_unresolved: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    /// The repo-relative files this task is expected to touch, as declared by
    /// whoever filed it. Consumed by [`crate::dedup::scope_overlap`] and
    /// [`crate::dedup::group_by_overlap`] to answer whether two queued tasks
    /// would collide if two sessions ran them at the same time.
    ///
    /// **An empty vector means "nobody declared a scope", NOT "this task
    /// touches nothing".** Those are different answers and collapsing them is
    /// the fail-open this field was added with a three-valued reader to avoid:
    /// `any()` over an empty set is `false`, so a bool-valued overlap check
    /// reports "does not overlap" for precisely the tasks whose overlap is
    /// UNKNOWN. `crates/condukt/src/schedule.rs`'s `Class::Parallel` arm hit
    /// exactly this and answers it by routing an undeclared task onto the
    /// serial track ("when in doubt, serialize"); the backlog side answers it
    /// by returning the third value [`crate::dedup::ScopeOverlap::Undeclared`]
    /// instead of a `false` (CLAUDE.md §3).
    ///
    /// Absent in every tasks.toml written before this field existed;
    /// `#[serde(default)]` loads those as an empty vector. The empty default is
    /// correct here BECAUSE empty is not read as "no overlap": a legacy record
    /// genuinely did not declare a scope, an empty vector is the faithful
    /// spelling of that, and the three-valued reader reports it as
    /// `Undeclared` rather than guessing either way.
    #[serde(default)]
    pub touched_files: Vec<String>,
    pub status: Status,
    #[serde(default)]
    pub notes: String,
    pub created_at: i64,
    pub updated_at: i64,
    /// Unix timestamp (seconds) before which this task is deferred.
    /// Absent in older tasks.toml files; treated as None (not deferred).
    #[serde(default)]
    pub defer_until: Option<i64>,
    /// Ordering weight (higher = surfaced sooner within the same priority tier).
    /// Carries a compass opportunity's weight so the source layer's queue order
    /// is driven by opportunity impact, not just priority + insertion time.
    /// Absent in older tasks.toml files; `#[serde(default)]` makes those load as
    /// 0.0, which preserves the legacy `(priority, created_at)` order exactly
    /// (all-equal weight → tie-break falls through to created_at).
    #[serde(default)]
    pub weight: f64,
    /// GitHub issue number this task was pushed to (Phase1: one-way push via
    /// `gh issue create`). Absent in older tasks.toml files; treated as None
    /// (not yet pushed).
    #[serde(default)]
    pub issue_number: Option<u64>,
    /// GitHub issue URL this task was pushed to. Absent in older tasks.toml
    /// files; treated as None (not yet pushed).
    #[serde(default)]
    pub issue_url: Option<String>,
    /// When this task's GitHub issue was observed **closed** by us (unix
    /// seconds), or `None` if it has not been.
    ///
    /// This field is deliberately the *only* record that the close happened,
    /// and its absence is what drives the retry. A close can fail for reasons
    /// that have nothing to do with the task being finished (gh absent, no
    /// network, auth expired, rate limit). Recording "done" locally while
    /// silently dropping that failure is how 60 finished tasks came to sit
    /// behind 60 still-open issues (measured 2026-08-14): the local store said
    /// the work was over and nothing anywhere said the mirror had not been
    /// updated. So the failure is not stored as a flag that could itself be
    /// wrong — it is stored as the *absence* of a confirmation, which
    /// `store::sync_plan` re-derives from scratch on every run. A close that
    /// did not happen is therefore indistinguishable from one never attempted,
    /// and both are retried, which is the safe direction: closing an
    /// already-closed issue is a no-op, whereas a lost close is invisible
    /// forever.
    #[serde(default)]
    pub issue_closed_at: Option<i64>,
    /// The value of [`rev`](Task::rev) at the moment this task's issue BODY was
    /// last confirmed pushed to GitHub, or `None` if it never has been.
    ///
    /// **This was `updated_at`-based first, and that was wrong.** The reasoning
    /// was that `backlog edit` always re-stamps `updated_at`, so comparing it
    /// against a recorded value could only OVER-report staleness (a title-only
    /// edit re-pushes an unchanged body — one redundant, idempotent write) and
    /// never UNDER-report a notes change. The flaw is resolution: `updated_at`
    /// counts whole seconds, so an edit landing in the SAME second as the push
    /// leaves it bit-identical and the change becomes invisible. Observed
    /// 2026-10-02 by `tests/mirror_gaps_after_0323.rs`
    /// (`a_pushed_body_goes_quiet_until_the_notes_change_again`): push, edit the
    /// notes, re-run — and the re-run planned nothing. That is a systematic,
    /// reproducible fail-open, not an unlikely one.
    ///
    /// A hash of the notes was the other candidate and is still rejected: a
    /// collision SKIPS a needed update, which is the same failure direction,
    /// and this crate carries no digest dependency. [`rev`](Task::rev) is exact
    /// and clock-independent, so it is the witness used here.
    ///
    /// Compared with `!=`, not `>`: a store merged from two checkouts can carry
    /// a lower `rev` than the stamp, and "the revision is not the one we pushed"
    /// must resolve to stale rather than to current (CLAUDE.md §3).
    ///
    /// Absent for every task that predates it, so every already-mirrored task
    /// reads as stale the first time it is examined — measured 2026-10-02: 471
    /// of 535 pending tasks hold an issue. That is why the body arm is opt-in
    /// (`sync --only body`) and is deliberately NOT part of
    /// [`crate::store::mirror_drift`]: wiring it into the default would
    /// manufacture a 471-item rewrite and a permanent SessionStart noise
    /// source, which is the exact shape already filed as backlog `7438ea3a`.
    #[serde(default)]
    pub issue_body_synced_rev: Option<u64>,
    /// How many times this task has been mutated, counting from 0 at creation.
    ///
    /// A logical clock, not a timestamp: it exists because `updated_at` cannot
    /// distinguish two changes inside one second (see
    /// [`issue_body_synced_rev`](Task::issue_body_synced_rev) for the measured
    /// failure that forced this field into existence). Every store mutator that
    /// re-stamps `updated_at` also bumps this, through the single helper
    /// `store::touch`, so the two can never drift apart.
    ///
    /// Saturating, so a long-lived task cannot wrap to 0 and read as fresh.
    /// Defaults to 0 for tasks written before it existed, which is why the
    /// stamp above is an `Option` — "rev 0" means "never mutated", not "never
    /// pushed", and conflating the two would mark an untouched task as synced.
    #[serde(default)]
    pub rev: u64,
    /// The latest repro attempt (`add --repro-test` / `confirm`). Absent on
    /// legacy rows and on findings filed without a repro test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repro: Option<Repro>,
    /// How this task was closed. Present on every row closed by this binary;
    /// absent on legacy terminal rows (which `audit-closures` classifies but
    /// never reopens).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closure: Option<Closure>,
    /// Why no repro test can be written (`add --untestable`, user ruling
    /// p-6ceabdc7), stored verbatim. Such a row has no `repro`: `recheck` does
    /// not cancel it, and `next` / `next --claim` still do not hand it out
    /// (ruling 2026-10-15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untestable: Option<String>,
}

impl Task {
    /// Returns priority derived from tags: "p0"→0, "p1"→1, "p2"→2, none→3.
    pub fn priority(&self) -> u8 {
        for tag in &self.tags {
            match tag.as_str() {
                "p0" => return 0,
                "p1" => return 1,
                "p2" => return 2,
                _ => {}
            }
        }
        3
    }

    /// Returns the first tag starting with "cycle:", if any.
    pub fn cycle_tag(&self) -> Option<&str> {
        self.tags
            .iter()
            .find(|t| t.starts_with("cycle:"))
            .map(|t| t.as_str())
    }

    /// Returns true if status is "pending" or "failed".
    /// Note: does NOT consider defer_until. Callers combine with is_deferred()
    /// to decide whether to surface a task.
    pub fn is_pending(&self) -> bool {
        matches!(self.status, Status::Pending | Status::Failed)
    }

    /// True when the row carries a repro whose outcome is `reproduced` — the
    /// only evidence that makes a `pending`/`failed` row a task (user ruling
    /// 2026-10-15: 「証拠だせ」). `next` / `next --claim` hand out nothing else.
    pub fn has_reproduced_repro(&self) -> bool {
        self.repro
            .as_ref()
            .is_some_and(|r| r.outcome == REPRO_REPRODUCED)
    }

    /// True when the row has no repro and records a non-blank `untestable`
    /// reason. A blank (hand-edited) reason does not count.
    pub fn is_untestable(&self) -> bool {
        self.repro.is_none()
            && self
                .untestable
                .as_deref()
                .is_some_and(|r| !r.trim().is_empty())
    }

    /// Returns true when the task is deferred past the given unix timestamp.
    /// A task with defer_until = None is never considered deferred.
    pub fn is_deferred(&self, now: i64) -> bool {
        matches!(self.defer_until, Some(t) if t > now)
    }

    /// True when the task should be *displayed* as `deferred`: its
    /// `defer_until` is in the future AND its status is not terminal. A
    /// `done` / `cancelled` task keeps its terminal status whatever its
    /// `defer_until` says (backlog 8cd825f3).
    pub fn is_displayed_deferred(&self, now: i64) -> bool {
        !self.status.is_terminal() && self.is_deferred(now)
    }

    /// Returns true when the task carries a [`TAG_WONTFIX`] tag (ASCII
    /// case-insensitive): a human ruling "do not implement" (backlog 016c2562).
    /// Such a task is never handed out by `next` / `next --claim`, whatever its
    /// status — a recorded ruling must not read as "not yet looked at".
    pub fn is_ruled_wontfix(&self) -> bool {
        self.tags
            .iter()
            .any(|t| t.trim().eq_ignore_ascii_case(TAG_WONTFIX))
    }
}

/// The tag recording a human "do not implement" ruling. Selection (`next`,
/// `next --claim`) excludes every task carrying it (backlog 016c2562).
pub const TAG_WONTFIX: &str = "wontfix";

/// The classification tags a blastguard task must carry (user ruling
/// 2026-11-14). At least one is required; several are allowed. `test-hygiene`
/// (user ruling 2026-12-29) classifies a red or stale test that is neither a
/// fail-open nor a false positive; the weekly metric counts it as neither.
pub const BLASTGUARD_CLASSIFICATION_TAGS: [&str; 3] =
    ["fail-open", "false-positive", "test-hygiene"];

/// User ruling 2026-11-14: a blastguard backlog item must be classified, so the
/// weekly metric `scripts/blastguard-discovery-rate.py` can count it.
///
/// A task is "blastguard" when its tags contain `blastguard` or its title
/// starts with `blastguard`, both compared case-insensitively. This is the
/// selection `is_blastguard` in that script uses. Returns the refusal message
/// when the task is blastguard and carries neither tag in
/// [`BLASTGUARD_CLASSIFICATION_TAGS`], else `None`. Both `backlog add` and
/// `backlog edit` (when `--tag` or `--title` is given) call this.
pub fn blastguard_classification_error(title: &str, tags: &[String]) -> Option<String> {
    let has = |want: &str| tags.iter().any(|t| t.trim().eq_ignore_ascii_case(want));
    let is_blastguard =
        has("blastguard") || title.trim_start().to_lowercase().starts_with("blastguard");
    if !is_blastguard || BLASTGUARD_CLASSIFICATION_TAGS.iter().any(|t| has(t)) {
        return None;
    }
    Some(format!(
        "REFUSED, nothing written: a blastguard task (tag `blastguard` or a title starting \
         with `blastguard`) must carry `--tag fail-open`, `--tag false-positive` or \
         `--tag test-hygiene` (user ruling 2026-11-14, test-hygiene 2026-12-29; the weekly metric scripts/blastguard-discovery-rate.py counts \
         unclassified items as unknown). Tags given: [{}]",
        tags.join(", ")
    ))
}

/// User ruling 2026-11-12 (scout L3 is not a task source): a scout candidate
/// whose only evidence lens is L3 (industry / web) is never adopted. Returns the
/// refusal message when `tags` carry `scout` and `L3` and no other lens tag
/// (`L1`, `L2`, `L4`, `L5`), else `None`. Tags are matched case-insensitively.
pub fn scout_l3_only_error(tags: &[String]) -> Option<String> {
    let has = |t: &str| tags.iter().any(|x| x.trim().eq_ignore_ascii_case(t));
    if has("scout") && has("L3") && !["L1", "L2", "L4", "L5"].iter().any(|l| has(l)) {
        Some(
            "a scout candidate whose only evidence lens is L3 (industry / web) is never adopted \
             as a task (user ruling 2026-11-12); L3 may only be a reference to a locally observed \
             problem, so file it under the lens that observed the problem"
                .to_string(),
        )
    } else {
        None
    }
}

/// Returns an error message when `status` is `Some` but not a recognised value,
/// else `None`. Centralised here (next to `STATUSES`) so the `--status` filter in
/// `main` can refuse it with a non-zero exit — a typo'd status used to silently
/// match nothing ("no tasks"), indistinguishable from a genuinely empty queue.
/// The message names the offending value and lists the valid ones.
pub fn status_warning(status: Option<&str>) -> Option<String> {
    match status {
        Some(s) if s.parse::<Status>().is_err() => Some(format!(
            "unknown status '{s}'; valid values are {}",
            join_statuses(&FILTER_STATUSES)
        )),
        _ => None,
    }
}

/// Like [`status_warning`] but for a status about to be WRITTEN (`edit
/// --status`): only [`STATUSES`] is accepted, so the derived `claimed` is
/// refused rather than persisted.
pub fn stored_status_error(status: Option<&str>) -> Option<String> {
    match status {
        Some(s) if !s.parse::<Status>().is_ok_and(|v| STATUSES.contains(&v)) => Some(format!(
            "unknown status '{s}' (not a storable status); valid values are {}",
            join_statuses(&STATUSES)
        )),
        _ => None,
    }
}

/// `a | b | c` over a status list, for the help / warning text.
pub fn join_statuses(list: &[Status]) -> String {
    list.iter()
        .map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Generate an 8-char hex ID from title and unix timestamp using FNV-1a 32-bit
/// (the shared `harness_core::hash` implementation).
pub fn new_id(title: &str, now: i64) -> String {
    let input = format!("{}\x00{}", title, now);
    harness_core::hash::fnv1a32_hex(&input)
}

/// Normalize a title for content-hashing: trim → Unicode NFKC → lowercase →
/// collapse any run of whitespace to a single space → strip leading/trailing
/// punctuation. This makes trivially-different phrasings of the same task
/// (extra spaces, casing, a trailing "!") collapse to the same normalized
/// string, so [`hashkey`] collides on them.
fn normalize_title(title: &str) -> String {
    let nfkc: String = title.trim().nfkc().collect();
    let lower = nfkc.to_lowercase();
    let collapsed = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace())
        .to_string()
}

/// Content key for cross-session dedup: a title+project fingerprint that is
/// ROBUST to trivial phrasing differences (whitespace, case, punctuation),
/// so the same underlying task always yields the same key regardless of who
/// typed it or how. Uses the shared `harness_core::hash::fnv1a64` (64-bit
/// FNV-1a), formatted as 16 lowercase hex digits. `\u{1f}` (unit separator)
/// joins the normalized title and the raw project path so two different
/// projects with the same title never collide.
pub fn hashkey(title: &str, project: &str) -> String {
    let norm_title = normalize_title(title);
    let input = format!("{}\u{1f}{}", norm_title, project);
    format!("{:016x}", harness_core::hash::fnv1a64(input.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// Dies if either selection arm (tag / case-insensitive title prefix) is
    /// dropped, or if an unrelated tag counts as a classification.
    #[test]
    fn blastguard_without_classification_is_an_error() {
        let msg = blastguard_classification_error("x", &tags(&["blastguard", "p1"]))
            .expect("blastguard tag, no classification");
        assert!(msg.contains("fail-open") && msg.contains("false-positive"));
        assert!(blastguard_classification_error("BlastGuard: allows X", &[]).is_some());
        assert!(blastguard_classification_error("blastguard", &tags(&["fp"])).is_some());
    }

    /// Dies if a classification tag is ignored or non-blastguard tasks are gated.
    #[test]
    fn classified_or_non_blastguard_is_ok() {
        assert!(blastguard_classification_error("blastguard: x", &tags(&["fail-open"])).is_none());
        assert!(
            blastguard_classification_error("x", &tags(&["Blastguard", "FALSE-POSITIVE"]))
                .is_none()
        );
        assert!(blastguard_classification_error("statusline gap", &[]).is_none());
        assert!(blastguard_classification_error("not blastguard first", &tags(&["p0"])).is_none());
    }

    fn make_task(tags: Vec<&str>, status: Status) -> Task {
        Task {
            id: "00000000".to_string(),
            title: "test".to_string(),
            project: "/tmp/proj".to_string(),
            project_unresolved: false,
            tags: tags.into_iter().map(|s| s.to_string()).collect(),
            status,
            notes: String::new(),
            created_at: 0,
            updated_at: 0,
            defer_until: None,
            weight: 0.0,
            issue_number: None,
            issue_url: None,
            issue_closed_at: None,
            issue_body_synced_rev: None,
            rev: 0,
            repro: None,
            untestable: None,
            closure: None,
            touched_files: Vec::new(),
        }
    }

    #[test]
    fn status_vocabulary_is_consistent() {
        // The set, lifecycle order, and the values the store actually writes
        // (add → pending, done → done, fail → failed, cancel → cancelled)
        // must agree, since STATUSES drives `edit --status` validation and
        // `is_pending`. (`edit --status` validates against STATUSES first,
        // then the close-evidence rule admits only pending / failed.)
        //
        // `cancelled` joined the list to resolve backlog `0dafa254`. It was NOT
        // added to make a failing assertion pass: the store already held such
        // rows (6 of 577, measured 2026-08-14) that no CLI path could write,
        // which left `store::sync_plan`'s NotPlanned close arm reachable only
        // from a hand-edited file. `cancelled` sits after `failed` because it
        // is reachable from `failed` (`pending|failed → cancelled`).
        assert_eq!(
            STATUSES,
            [STATUS_PENDING, STATUS_DONE, STATUS_FAILED, STATUS_CANCELLED]
        );
        assert_eq!(STATUSES, ["pending", "done", "failed", "cancelled"]);
        // The filter vocabulary is the stored one plus the derived `claimed`.
        assert_eq!(&FILTER_STATUSES[..4], &STATUSES[..]);
        assert_eq!(FILTER_STATUSES[4], "claimed");
        assert!(!STATUSES.contains(&Status::Claimed));
        // `open` is hypothesis's vocabulary, never backlog's.
        assert!("open".parse::<Status>().is_err());
        // `claimed` is DERIVED from the untracked claim ledger for display and
        // is never persisted as a status. Listing it here would make
        // `--status claimed` settable, which is a different thing from being
        // filterable — so its absence is load-bearing, not an oversight.
        assert!(!STATUSES.contains(&Status::Claimed));
        // is_pending agrees with the vocabulary it filters on. `cancelled` is
        // terminal, so it must NOT be pending — a cancelled task is off the
        // queue, not waiting on it.
        assert!(make_task(vec![], STATUS_PENDING).is_pending());
        assert!(make_task(vec![], STATUS_FAILED).is_pending());
        assert!(!make_task(vec![], STATUS_DONE).is_pending());
        assert!(!make_task(vec![], STATUS_CANCELLED).is_pending());
    }

    #[test]
    fn status_warning_flags_unknown_and_suggests_valid() {
        // An invalid filter (the classic typo: hypothesis's `open`) must warn and
        // enumerate the valid values so the empty result isn't mistaken for an
        // empty queue.
        let w = status_warning(Some("open")).expect("unknown status warns");
        assert!(w.contains("unknown status 'open'"), "got: {w}");
        assert!(w.contains("pending"), "must suggest valid values: {w}");
        assert!(w.contains("done"), "must suggest valid values: {w}");
        assert!(w.contains("failed"), "must suggest valid values: {w}");
    }

    #[test]
    fn status_warning_silent_for_valid_or_absent() {
        assert!(status_warning(Some("pending")).is_none());
        assert!(status_warning(Some("done")).is_none());
        assert!(status_warning(Some("failed")).is_none());
        assert!(status_warning(Some("cancelled")).is_none());
        assert!(status_warning(Some("claimed")).is_none());
        // No filter at all → no warning (listing everything is legitimate).
        assert!(status_warning(None).is_none());
    }

    #[test]
    fn priority_p0() {
        assert_eq!(
            make_task(vec!["p0", "cycle:test-fix"], STATUS_PENDING).priority(),
            0
        );
    }

    #[test]
    fn priority_p1() {
        assert_eq!(make_task(vec!["p1"], STATUS_PENDING).priority(), 1);
    }

    #[test]
    fn priority_p2() {
        assert_eq!(make_task(vec!["p2"], STATUS_PENDING).priority(), 2);
    }

    #[test]
    fn priority_none() {
        assert_eq!(make_task(vec![], STATUS_PENDING).priority(), 3);
    }

    #[test]
    fn cycle_tag_found() {
        let t = make_task(vec!["p1", "cycle:test-fix"], STATUS_PENDING);
        assert_eq!(t.cycle_tag(), Some("cycle:test-fix"));
    }

    #[test]
    fn cycle_tag_none() {
        let t = make_task(vec!["p1"], STATUS_PENDING);
        assert_eq!(t.cycle_tag(), None);
    }

    #[test]
    fn is_pending_true_for_pending_and_failed() {
        assert!(make_task(vec![], STATUS_PENDING).is_pending());
        assert!(make_task(vec![], STATUS_FAILED).is_pending());
    }

    #[test]
    fn is_pending_false_for_others() {
        assert!("running".parse::<Status>().is_err());
        assert!(!make_task(vec![], STATUS_DONE).is_pending());
    }

    #[test]
    fn new_id_returns_8_hex_chars() {
        let id = new_id("hello", 1234567890);
        assert_eq!(id.len(), 8);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn new_id_is_deterministic() {
        assert_eq!(new_id("task", 100), new_id("task", 100));
    }

    #[test]
    fn new_id_differs_for_different_inputs() {
        assert_ne!(new_id("task-a", 100), new_id("task-b", 100));
        assert_ne!(new_id("task", 100), new_id("task", 101));
    }

    // --- hashkey (content key for cross-session dedup) ---

    #[test]
    fn hashkey_is_16_hex_chars() {
        let h = hashkey("Fix login", "/repo");
        assert_eq!(h.len(), 16);
        assert!(h.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn hashkey_normalizes_trivial_phrasing_differences() {
        // Whitespace, casing, punctuation must not matter — same underlying
        // task, same key.
        assert_eq!(hashkey("Fix login", "/r"), hashkey("  fix   LOGIN! ", "/r"));
    }

    #[test]
    fn hashkey_differs_across_projects() {
        assert_ne!(
            hashkey("Fix login", "/repo-a"),
            hashkey("Fix login", "/repo-b")
        );
    }

    #[test]
    fn hashkey_differs_for_different_titles() {
        assert_ne!(
            hashkey("Fix login", "/repo"),
            hashkey("Fix logout", "/repo")
        );
    }

    // --- is_deferred tests ---

    #[test]
    fn is_deferred_none_is_never_deferred() {
        let t = make_task(vec![], STATUS_PENDING);
        assert!(!t.is_deferred(0));
        assert!(!t.is_deferred(9_999_999_999));
    }

    #[test]
    fn is_deferred_future_timestamp_returns_true() {
        let mut t = make_task(vec![], STATUS_PENDING);
        t.defer_until = Some(2_000);
        // now = 1_000 < 2_000  →  deferred
        assert!(t.is_deferred(1_000));
    }

    #[test]
    fn is_deferred_past_timestamp_returns_false() {
        let mut t = make_task(vec![], STATUS_PENDING);
        t.defer_until = Some(500);
        // now = 1_000 >= 500  →  not deferred
        assert!(!t.is_deferred(1_000));
    }

    #[test]
    fn is_deferred_equal_timestamp_returns_false() {
        let mut t = make_task(vec![], STATUS_PENDING);
        t.defer_until = Some(1_000);
        // defer_until == now  →  not deferred (> is strict)
        assert!(!t.is_deferred(1_000));
    }

    /// backlog 016c2562: the ruling tag is matched ASCII case-insensitively and
    /// trimmed, exactly as the docstring states; other tags never match.
    #[test]
    fn is_ruled_wontfix_matches_case_insensitively_and_trimmed() {
        for tag in ["wontfix", "WontFix", "WONTFIX", " wontfix "] {
            assert!(
                make_task(vec![tag], STATUS_PENDING).is_ruled_wontfix(),
                "{tag:?} must count as a wontfix ruling"
            );
        }
        for tags in [vec![], vec!["p1"], vec!["wontfixable"], vec!["not-wontfix"]] {
            assert!(
                !make_task(tags.clone(), STATUS_PENDING).is_ruled_wontfix(),
                "{tags:?} must not count as a wontfix ruling"
            );
        }
    }

    #[test]
    fn is_pending_unaffected_by_defer_until() {
        // is_pending must ignore defer_until; callers decide with is_deferred()
        let mut t = make_task(vec![], STATUS_PENDING);
        t.defer_until = Some(9_999_999_999);
        assert!(t.is_pending());
    }

    #[test]
    fn serde_roundtrip_without_defer_until() {
        // Older tasks.toml records that lack defer_until must deserialize fine.
        let json = r#"{
            "id": "abcd1234",
            "title": "old task",
            "project": "/tmp/p",
            "tags": [],
            "status": "pending",
            "notes": "",
            "created_at": 0,
            "updated_at": 0
        }"#;
        let t: Task = serde_json::from_str(json).expect("deserialize without defer_until");
        assert!(t.defer_until.is_none());
        // weight is also absent in this legacy record → defaults to 0.0,
        // which keeps legacy tasks ordering identically to before.
        assert_eq!(t.weight, 0.0);
    }

    #[test]
    fn serde_roundtrip_without_issue_fields() {
        // Older tasks.toml records that lack issue_number/issue_url must
        // deserialize fine (backward compat for the GitHub push feature).
        let json = r#"{
            "id": "abcd1234",
            "title": "old task",
            "project": "/tmp/p",
            "tags": [],
            "status": "pending",
            "notes": "",
            "created_at": 0,
            "updated_at": 0
        }"#;
        let t: Task = serde_json::from_str(json).expect("deserialize without issue fields");
        assert!(t.issue_number.is_none());
        assert!(t.issue_url.is_none());
    }

    // =============================================================================

    /// Back-compat: a tasks.toml record written before `issue_closed_at`
    /// existed must load as `None` — i.e. "we have no confirmation that this
    /// issue was closed", which is what drives the retry. A `#[serde(default)]`
    /// on an `Option` is the right default here precisely because the
    /// restrictive reading (retry the close; closing twice is a no-op) IS the
    /// `None` reading.
    /// Dies if `#[serde(default)]` is dropped from `issue_closed_at` (every
    /// legacy record then fails to deserialize — the whole store stops
    /// loading).
    #[test]
    fn serde_roundtrip_without_issue_closed_at() {
        let json = r#"{
            "id": "abcd1234",
            "title": "old task",
            "project": "/tmp/p",
            "tags": [],
            "status": "done",
            "notes": "",
            "created_at": 0,
            "updated_at": 0,
            "issue_number": 42,
            "issue_url": "https://github.com/owner/repo/issues/42"
        }"#;
        let t: Task = serde_json::from_str(json).expect("deserialize without issue_closed_at");
        assert_eq!(t.issue_number, Some(42));
        assert!(
            t.issue_closed_at.is_none(),
            "an absent issue_closed_at must read as None (unconfirmed), so the close is retried"
        );
    }

    /// (A) Back-compat: a tasks.toml record written before `touched_files`
    /// existed must load, with the field reading as an EMPTY declaration.
    /// `#[serde(default)]` is what makes that true; without it every legacy
    /// record fails to deserialize and the whole store stops loading.
    ///
    /// The empty vector is the honest reading of "this record never declared a
    /// scope" — and it is safe to default to only because the reader
    /// (`crate::dedup::scope_overlap`) answers an empty declaration with the
    /// third value `Undeclared` rather than with "does not overlap".
    /// Dies if `#[serde(default)]` is dropped from `touched_files`.
    #[test]
    fn serde_roundtrip_without_touched_files() {
        let json = r#"{
            "id": "abcd1234",
            "title": "old task",
            "project": "/tmp/p",
            "tags": [],
            "status": "pending",
            "notes": "",
            "created_at": 0,
            "updated_at": 0
        }"#;
        let t: Task = serde_json::from_str(json).expect("deserialize without touched_files");
        assert!(
            t.touched_files.is_empty(),
            "an absent touched_files must read as an empty (undeclared) scope"
        );
    }

    /// A record that DOES declare a scope round-trips with the entries intact —
    /// otherwise a declared scope silently degrades into an undeclared one on
    /// the next save/load cycle.
    /// Dies if the field is marked `#[serde(skip)]`.
    #[test]
    fn touched_files_roundtrips_through_serde() {
        let mut t = make_task(vec![], STATUS_PENDING);
        t.touched_files = vec![
            "crates/backlog/src/task.rs".to_string(),
            "crates/backlog/src/dedup.rs".to_string(),
        ];
        let json = serde_json::to_string(&t).unwrap();
        let back: Task = serde_json::from_str(&json).unwrap();
        assert_eq!(back.touched_files, t.touched_files);
    }

    /// A record that DOES carry the field round-trips through serde with the
    /// value intact — the stamp must survive a save/load cycle or every sync
    /// re-closes every issue.
    /// Dies if the field is marked `#[serde(skip)]`.
    #[test]
    fn issue_closed_at_roundtrips_through_serde() {
        let mut t = make_task(vec![], STATUS_DONE);
        t.issue_number = Some(42);
        t.issue_closed_at = Some(1_800_000_000);
        let json = serde_json::to_string(&t).unwrap();
        let back: Task = serde_json::from_str(&json).unwrap();
        assert_eq!(back.issue_closed_at, Some(1_800_000_000));
        assert_eq!(back.issue_number, Some(42));
    }
}
