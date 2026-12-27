//! Evidence ledger: per-requirement RED / GREEN / PASS records for a target,
//! and the checks over them (`verify`, `report`).
//!
//! # Ledger layout
//!
//! One file per target, `<state_dir>/targets/<state_key>/evidence.json` (next
//! to `registration.json` / `ratification.json`; never inside the target):
//!
//! ```text
//! {"schema": 2, "records": [
//!   {"fingerprint": "<spec sha256>", "req": "R1", "kind": "red", "cmd": "...", "exit_code": 1,
//!    "head": "<40 lowercase hex>", "dirty": false, "ratified_head": "<40 lowercase hex>"},
//!   ...
//! ]}
//! ```
//!
//! `head` is the target HEAD commit ([`crate::git::head`]) and `dirty` whether
//! the target work tree differed from it ([`crate::git::is_dirty`]: untracked
//! files count, ignored files do not), both observed immediately **before**
//! `CMD` ran. `ratified_head` is the ratification head `R` in force when the
//! record was written (its **evidence epoch**). A ledger written by an earlier
//! fde (`schema: 1`, records without `head` / `dirty` / `ratified_head`) is
//! still read; its records keep no `head` (and are carried over without one
//! when the ledger is next rewritten as schema 2). In schema 2 a record has
//! `head` and `dirty` together with `ratified_head`, `head` and `dirty`
//! without it (written by an fde before epochs), or none of the three
//! (carried over); anything else, or an unknown schema, makes the ledger
//! `Undetermined`. Current schema is 4 (later than the example above): a record
//! may also carry `confinement` (schema 3+), `os` / `recorded_at` / `imported_from`
//! (schema 4 only; earlier schemas with them are corrupt) — see `evidence/transfer.rs`.
//!
//! Records are append-only and kept in recording order. A record **counts**
//! only when its `fingerprint` equals the *current* ratified fingerprint
//! **and** its `ratified_head` equals the *current* ratification head (the one
//! exception, a carried RED, is described below). Every
//! other record is **stale**: kept on disk, but ignored by recording
//! preconditions, `verify` and `report` (which counts them on its `ignored:`
//! line). A re-ratification of the same spec bytes at a different HEAD —
//! after a reset to another commit, but also at a descendant of the old head
//! — therefore starts a new evidence epoch: the earlier evidence leaves every
//! answer and the requirements must be measured again. A re-ratification of
//! *changed* spec bytes starts a new epoch too, with one exception (spec
//! fde-change, human decision A3): the RED records of the requirements whose
//! fingerprint is unchanged are carried over, but only when at least one
//! requirement changed (nothing carries when every requirement fingerprint is
//! equal) and only the REDs whose recorded head lies between the old and the
//! new ratified HEAD (listed in `ratification.json`
//! `carried`, by ledger position); they count as the RED of the new epoch; their
//! GREEN must be taken again, with the same `CMD`, in the new epoch. Anything
//! that cannot be decided counts as changed. The ledger is never rewritten. Re-ratifying at the
//! same HEAD keeps the epoch (and the records counting). That a new epoch
//! discards earlier evidence even at a descendant HEAD is kept as is by user
//! ruling (2026-11-04). A record that
//! matches the current fingerprint but has no `ratified_head` (written by an
//! earlier fde) cannot be placed in an epoch; no epoch is guessed for it, and
//! recording, `verify` and `report` answer `Undetermined` while one exists.
//! The file is rewritten atomically (temp file + rename,
//! [`crate::state::write_json_atomic`]). The read-modify-write of the ledger
//! (read, authoritative precondition check, push, atomic write, and the
//! streak reset after a recorded success) runs under an exclusive advisory
//! lock on `evidence.lock` in the same directory
//! ([`crate::state::locked_update`]), so concurrent recorders of different
//! requirements lose no record; the lock is not held while `CMD` runs. A lock
//! not taken within the bound is `Undetermined`.
//!
//! # Recording (`record`)
//!
//! In this order, the first answer wins:
//!
//! 1. Ratification is observed ([`crate::ratify::observe`]). Not registered,
//!    registered but unratified, or spec changed since ratification is a
//!    determined refusal (`Violation`); an unreadable store/spec is
//!    `Undetermined`. A legacy ratification without a recorded HEAD
//!    ([`crate::ratify::Provenance::Legacy`]) is `Undetermined` (re-ratify).
//!    The current target HEAD is then observed and the ratification head `R`
//!    must be an ancestor of, or equal to, it (`git merge-base --is-ancestor`);
//!    "not an ancestor" (reset, branch switch, rewritten history) or any
//!    failure to observe or compare is `Undetermined`, naming both commits.
//! 2. The ratified spec bytes are parsed as specforge Spec IR TOML
//!    (`[spec] id`, `[[requirement]] id`). Unparsable, a missing/empty id or a
//!    duplicate requirement id is `Undetermined`. A `--req` that is not a
//!    requirement of the spec, or an empty `--cmd`, is `Violation`.
//! 3. The state dir must lie outside the target (`Violation` otherwise).
//! 4. The ledger is read; unreadable, corrupt, unknown schema, internally
//!    inconsistent (see `evaluate`), or holding a current-fingerprint record
//!    without `ratified_head` is `Undetermined`.
//! 5. Preconditions over the counted (current-epoch) records only
//!    (`Violation` when unmet, without running `CMD`): GREEN needs an earlier
//!    RED for the same requirement **and the same `CMD` text**; PASS needs
//!    that the requirement has no RED at all (a requirement with a RED is
//!    closed by its GREEN, not by a PASS). RED has no precondition. A stale
//!    RED neither enables a GREEN nor blocks a PASS.
//! 6. Immediately before `CMD` runs, the target HEAD and dirty flag are
//!    observed (they become the record's `head` / `dirty`) and the step-1
//!    ancestry check is repeated against that HEAD; any failure is
//!    `Undetermined` and `CMD` does not run.
//!    `CMD` runs **confined** (spec `fde-evidence-confine`) as
//!    `sandbox-exec -p PROFILE /bin/sh -c CMD` (macOS `/usr/bin/sandbox-exec`)
//!    or, on Linux (WSL), as `bwrap --die-with-parent --ro-bind / / --dev /dev --remount-ro /dev --proc /proc BINDS /bin/sh -c CMD` (a `kind = "smoke"` requirement adds `--unshare-pid` and the frame of `smoke.rs`, fde-t11)
//!    (bubblewrap, user ruling ab3d047d; see the Linux paragraph below), with cwd= the target root, stdin null, the repo-relocating `GIT_*`
//!    variables removed, `TMPDIR` set to a fresh private per-invocation
//!    directory (mode 0700, under the parent temp dir), bounded by
//!    [`CMD_TIMEOUT`]. The generated profile is `(allow default)` plus
//!    `(deny file-write*)`, re-allowing writes only to this allow-set (paths
//!    symlink-resolved, since the sandbox matches real paths): the target
//!    root, the private TMPDIR, `/dev/null`, `/dev/tty`, `$CARGO_TARGET_DIR`
//!    when set, `$CARGO_HOME/registry` and `$CARGO_HOME/git` (else
//!    `$HOME/.cargo/registry` / `$HOME/.cargo/git`), and `$RUSTUP_HOME` (else
//!    `$HOME/.rustup`). Every other write — the parent `$TMPDIR`,
//!    `/private/tmp`, `/private/var/folders`, `$HOME` — is denied; reads and
//!    network are not restricted. Before **every** `CMD` the preflight
//!    `sandbox-exec -p PROFILE /usr/bin/true` runs; a refusal — the private
//!    TMPDIR or the profile cannot be made, sandbox-exec is missing or cannot
//!    be spawned, the probe exits non-zero, or the host is neither macOS nor
//!    Linux — is `Undetermined` (exit 2, reason on stderr), `CMD` does not run
//!    and nothing is recorded. The unsupported-platform refusal is
//!    compile-checked only (`#[cfg(not(any(target_os = "macos", target_os =
//!    "linux")))]`); it has not been observed running.
//!    **Linux**: bubblewrap is looked up only at the fixed absolute paths
//!    `/usr/bin/bwrap` then `/bin/bwrap` (never through `PATH`, which a fake
//!    `bwrap` could use to disable the confinement). The same allow-set is
//!    bind-mounted writable (`--bind`; `/dev/null` and `/dev/tty` with
//!    `--dev-bind`) over `--ro-bind / /`, so everything else is read-only;
//!    network and reads are not restricted. An allow-set entry that does not
//!    exist is left out (bwrap cannot bind it; fewer writes, never more), so
//!    e.g. a `CARGO_TARGET_DIR` that does not exist yet is not creatable by
//!    `CMD`. Before **every** `CMD` two preflights run: (a) `bwrap ...
//!    /usr/bin/true` must exit 0; (b) inside bwrap a write to an existing
//!    directory outside the allow-set (the parent of the private TMPDIR, else
//!    `$HOME`; chosen only when the same write succeeds outside bwrap) is
//!    attempted together with a write to the private TMPDIR, and the outside
//!    write must fail while the private one succeeds. A write that succeeds
//!    means the confinement is not in effect, which is `Undetermined` (exit
//!    2). The path where `bwrap` is absent is **not observed** (this host has
//!    bwrap; no test removes it). There is no env var or flag to change
//!    or skip the confinement (the test overrides exist only under
//!    `#[cfg(test)]`). A write the sandbox denies is part of `CMD`'s
//!    environment: `CMD` simply sees the error and its exit status is judged
//!    as usual. The private TMPDIR is removed after `CMD`; a failed removal is
//!    a stderr warning and changes neither the answer nor the record.
//!    The **exit status** decides: RED needs a non-zero
//!    exit, GREEN and PASS need exit 0; the other outcome is `Violation`. A
//!    spawn failure, a signal (no exit code), a timeout, unreadable output, or
//!    exit 126/127 (the shell could not execute / find the command, so nothing
//!    was tested) is `Undetermined` and records nothing. A RED with a non-zero
//!    exit whose whole stdout or stderr contains `read-only file system` (any
//!    case), `EROFS` or `os error 30` is also `Undetermined` and records
//!    nothing (backlog a0d3818d): CMD may have failed writing to the sandbox's
//!    read-only file system, even if other, real failures are mixed in. The
//!    match is on the words, so a CMD that prints them for another reason is
//!    refused too. GREEN and PASS are not inspected. The words are those of
//!    Linux (`bwrap`); the macOS `sandbox-exec` denial is not detected.
//! 7. Right after `CMD` exits — before its exit status is judged — the target
//!    HEAD is observed again (user ruling 2026-11-04). If it cannot be
//!    observed, or differs in any way from the step-6 HEAD (moved back, moved
//!    forward to a new descendant commit, or anything else), the answer is
//!    `Undetermined`, naming both commits and saying HEAD changed while `CMD`
//!    ran, and nothing is recorded — whatever the exit status was. Forward
//!    movement is refused too (coordinator decision under that ruling): the
//!    record's `head` would no longer describe the tree `CMD`'s result belongs
//!    to, and the history rule (`R <= H <= C`) could otherwise be satisfied by
//!    a `CMD` that commits its own fix. Only these two observations are
//!    compared: a `CMD` that moves HEAD and then restores it (commit then
//!    `reset --hard` back, checkout away and back) is not detected.
//! 8. Ratification is observed again: if it is no longer ratified with the
//!    same fingerprint and the same recorded HEAD / dirty flag, nothing is
//!    recorded (`Violation`).
//! 9. The ledger is re-read, the step-4 / step-5 checks repeated against it,
//!    the record (with `ratified_head` = the ratification head) appended, and
//!    the file written atomically. Only a successful write is `Clean`.
//!
//! # Completeness (`verify`, `report`)
//!
//! Per requirement, over the counted (current-epoch) records in order: a requirement
//! is **unresolved** while some RED `CMD` has no later GREEN with the same
//! `CMD`; otherwise it is **complete** when it has a GREEN (after its RED);
//! otherwise it is **PASS-only** when it has a PASS; otherwise it is
//! **unmeasured**. A PASS-only requirement is **not** complete (user ruling
//! 2026-11-04): `fde evidence pass` still records the PASS, but only a later
//! RED then GREEN completes the requirement (PASS → RED → GREEN is complete).
//! `verify` is `Clean` only when every requirement of the ratified spec is
//! complete; otherwise it is a `Violation` naming each incomplete requirement
//! (`(PASS only, never RED then GREEN)` for a PASS-only one).
//!
//! `report` applies the same bar (user ruling 2026-11-03: "Exit 0 only when
//! it is ratified and every requirement is verified RED→GREEN"), and its
//! `complete: N of M` line counts only GREEN after RED. The two differ only
//! for an unratified target: a determined `Violation` for `report`, while
//! `verify` answers it `Undetermined`.
//!
//! # History (`verify`, `report`)
//!
//! Before either answers, the evidence must lie on the ratified history
//! (forward history only): with `R` the ratification head, `C` the current
//! target HEAD and `H` the `head` of each counted (current-epoch) record, `R`
//! must be an ancestor of or equal to `C`, and `R <= H <= C` for every counted
//! record. Stale records are not checked (they do not count). A legacy
//! ratification (no `R`), a current-fingerprint record without
//! `ratified_head`, a counted record without `head`, a `C` that cannot be
//! observed, any "not an ancestor" answer, or any failed comparison (e.g. a
//! commit unknown to the repository) is `Undetermined`: `verify` exits 2 and
//! `report` exits 2 without text. After a reset off the ratified line, a
//! human re-ratifying at the new HEAD starts a new epoch, so the answer
//! becomes "unmeasured" (1) until evidence is recorded again.
//! `dirty` is recorded and shown by `report` but is not by itself
//! disqualifying.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use harness_core::boundary;
use harness_core::verdict::{Determination, Verdict};

use crate::git::path_git;
use crate::ratify::{self, Observed, Provenance, RatifiedSpec};
use crate::state;
use crate::target::ResolvedTarget;

/// Schema version of the ledger file as written now (records carry `head` /
/// `dirty`).
const SCHEMA: u32 = 4;
/// Schema 3 (records may carry `confinement` but no `os` / `recorded_at` /
/// `imported_from`), still read.
const CONFINEMENT_SCHEMA: u32 = 3;
/// Schema 2 (records have `head` / `dirty` but no `confinement`), still read.
/// A record without `confinement` stays without it (reported as 不明).
const PRE_CONFINEMENT_SCHEMA: u32 = 2;
/// The earliest ledger schema (records without `head` / `dirty`), still read.
const LEGACY_SCHEMA: u32 = 1;
pub(crate) const LEDGER_FILE: &str = "evidence.json";

/// Upper bound on one evidence command. A command that has not exited by
/// then is undetermined (its process group is killed), never a pass or a fail.
pub const CMD_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// Which observation an `evidence` record claims.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// `CMD` was run and observed failing (the RED half of F->P).
    Red,
    /// `CMD` was run and observed passing after a recorded RED.
    Green,
    /// `CMD` was run and observed passing (no RED claimed).
    Pass,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::Red => "RED",
            Kind::Green => "GREEN",
            Kind::Pass => "PASS",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    fingerprint: String,
    req: String,
    kind: Kind,
    cmd: String,
    exit_code: i32,
    /// Target HEAD observed before `CMD` ran; `None` only for a record
    /// written by an earlier fde (schema 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    head: Option<String>,
    /// Whether the target work tree was dirty then; present exactly when
    /// `head` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    dirty: Option<bool>,
    /// The ratification head `R` in force when the record was written (its
    /// evidence epoch). `None` only for a record written by an earlier fde;
    /// present only together with `head` / `dirty`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ratified_head: Option<String>,
    /// `outside` / `undetected` ([`crate::sandbox_cfg::Confinement`]), written
    /// from schema 3 on. `None` for a record written before: its confinement
    /// is unknown, never read as inside or outside.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    confinement: Option<String>,
    /// Who observed this record (`--author`); `None` when not given (older
    /// rows, or a caller that did not say): unknown, never "same" or "different".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    /// tdd task whose oracle confirmed this GREEN (`--tdd-task`); `None` otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tdd_task: Option<String>,
    /// fde-t22: recording OS, unix seconds, import origin (schema 4 on; `None` = unknown).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    os: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recorded_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    imported_from: Option<transfer::ImportedFrom>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    schema: u32,
    records: Vec<Record>,
}

/// The parts of a specforge Spec IR TOML fde reads. Other keys are ignored.
#[derive(Debug, serde::Deserialize)]
struct SpecDoc {
    spec: SpecHeader,
    #[serde(default)]
    requirement: Vec<SpecRequirement>,
}

#[derive(Debug, serde::Deserialize)]
struct SpecHeader {
    id: String,
}

#[derive(Debug, serde::Deserialize)]
struct SpecRequirement {
    id: String,
    /// fde-delegate-all R8: ids this requirement waits for (absent = independent).
    #[serde(default)]
    depends_on: Vec<String>,
}

/// Requirement ids of the ratified spec, in spec order. `Undetermined` when
/// the bytes are not UTF-8 / not the expected TOML, an id is empty, or a
/// requirement id repeats. An empty list is returned as `Known(vec![])`; the
/// callers decide what an empty set means (it is never "complete").
#[track_caller]
pub(crate) fn requirement_ids_of(path: &Path, bytes: &[u8]) -> Determination<Vec<String>> {
    match requirement_graph_of(path, bytes) {
        Determination::Known(g) => Determination::known(g.into_iter().map(|(id, _)| id).collect()),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Requirement ids with their `depends_on` ids, in spec order. A `depends_on`
/// naming an id the spec does not define is `Undetermined` (the spec is
/// invalid, so it does not ratify).
#[track_caller]
pub(crate) fn requirement_graph_of(
    path: &Path,
    bytes: &[u8],
) -> Determination<Vec<(String, Vec<String>)>> {
    let text = match std::str::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => {
            return Determination::undetermined(format!(
                "spec {} is not UTF-8: {e}",
                path.display()
            ))
        }
    };
    let doc: SpecDoc = match toml::from_str(text) {
        Ok(d) => d,
        Err(e) => {
            return Determination::undetermined(format!(
                "spec {} is not a readable Spec IR TOML: {e}",
                path.display()
            ))
        }
    };
    if doc.spec.id.trim().is_empty() {
        return Determination::undetermined(format!(
            "spec {} has an empty [spec] id",
            path.display()
        ));
    }
    let mut seen = BTreeSet::new();
    let mut ids = Vec::new();
    for r in doc.requirement {
        if r.id.trim().is_empty() {
            return Determination::undetermined(format!(
                "spec {} has a requirement with an empty id",
                path.display()
            ));
        }
        if !seen.insert(r.id.clone()) {
            return Determination::undetermined(format!(
                "spec {} lists requirement {} more than once",
                path.display(),
                r.id
            ));
        }
        ids.push((r.id, r.depends_on));
    }
    for (id, deps) in &ids {
        for d in deps {
            if !seen.contains(d) {
                return Determination::undetermined(format!(
                    "spec {} requirement {id} has depends_on naming unknown requirement {d}",
                    path.display()
                ));
            }
        }
    }
    Determination::known(ids)
}

/// The reason a spec's `depends_on` is invalid (it names an id the spec does
/// not define), or `None`. Only this one check: a spec that does not parse as
/// a requirement set is NOT judged here (ratification of such a spec keeps its
/// earlier behaviour; the readers that need the set refuse it themselves).
pub(crate) fn unknown_depends_on(path: &Path, bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let doc: SpecDoc = toml::from_str(text).ok()?;
    let ids: BTreeSet<&str> = doc.requirement.iter().map(|r| r.id.as_str()).collect();
    for r in &doc.requirement {
        for d in &r.depends_on {
            if !ids.contains(d.as_str()) {
                return Some(format!(
                    "spec {} requirement {} has depends_on naming unknown requirement {d}",
                    path.display(),
                    r.id
                ));
            }
        }
    }
    None
}

/// [`requirement_ids_of`] on the ratified spec's own bytes.
#[track_caller]
fn requirement_ids(spec: &RatifiedSpec) -> Determination<Vec<String>> {
    requirement_ids_of(&spec.path, &spec.bytes)
}

fn ledger_path(target: &ResolvedTarget, state_dir: &Path) -> PathBuf {
    state::target_dir(state_dir, &target.state_key).join(LEDGER_FILE)
}

/// Evidence state of one requirement.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ReqState {
    /// Some RED `CMD`s have no later GREEN with the same `CMD`.
    Unresolved { open: Vec<String> },
    /// Every RED is followed by its GREEN, and there is at least one GREEN.
    GreenAfterRed { cmds: Vec<String> },
    /// No RED; at least one PASS.
    Pass { cmds: Vec<String> },
    /// A `kind = "guard"` requirement (fde-t15) with no RED and at least one
    /// counted PASS: a regression guard, complete on a PASS.
    GuardPass { cmds: Vec<String> },
    /// No counted (current-epoch) record at all.
    Unmeasured,
    /// A record of this requirement cannot be read (fde-delegate-all R9): the
    /// requirement is recorded as undetermined, never complete.
    Undetermined { why: String },
}

impl ReqState {
    /// Only GREEN after RED is complete (user ruling 2026-11-04: a PASS-only
    /// requirement is not complete).
    fn complete(&self) -> bool {
        matches!(
            self,
            ReqState::GreenAfterRed { .. } | ReqState::GuardPass { .. }
        )
    }
}

/// Why requirement `id` in state `st` is not complete, or `None` when it is
/// (shared by `verify` and `report`, so both name the same reasons).
fn incomplete_reason(id: &str, st: &ReqState) -> Option<String> {
    match st {
        ReqState::GreenAfterRed { .. } | ReqState::GuardPass { .. } => None,
        ReqState::Unresolved { open } => Some(format!("{id} (RED without GREEN: {open:?})")),
        ReqState::Pass { .. } => Some(format!("{id} (PASS only, never RED then GREEN)")),
        ReqState::Unmeasured => Some(format!("{id} (no evidence)")),
        ReqState::Undetermined { why } => Some(format!("{id} (undetermined: {why})")),
    }
}

/// Per-requirement accumulation over the ledger.
#[derive(Default)]
struct Acc {
    red_cmds: BTreeSet<String>,
    open: Vec<String>,
    greens: Vec<String>,
    passes: Vec<String>,
}

fn push_unique(v: &mut Vec<String>, s: &str) {
    if !v.iter().any(|x| x == s) {
        v.push(s.to_owned());
    }
}

/// Where one counted record was taken.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecordAt {
    /// Position in the ledger (for messages).
    index: usize,
    kind: Kind,
    /// `None` only for a record written by an earlier fde.
    head: Option<String>,
    dirty: Option<bool>,
    /// For a carried-over RED: the head of the ratification it was recorded
    /// under (its own `R_old`, the lower bound of the history rule).
    carried_from: Option<String>,
    /// fde-t22: recording OS (`None` = unknown) and import origin.
    os: Option<String>,
    imported: Option<transfer::ImportedFrom>,
}

/// The evaluated ledger against the requirements of one ratified spec.
struct Evaluation {
    states: Vec<(String, ReqState)>,
    /// Counted (current-epoch) records per requirement, in ledger
    /// order; parallel to `states`.
    records: Vec<Vec<RecordAt>>,
    /// Records from an earlier ratification (another fingerprint, or another
    /// ratification head), ignored.
    stale: usize,
    /// Ledger positions of current-fingerprint records without a
    /// `ratified_head` (written by an earlier fde): their epoch is unknown, so
    /// they are neither counted nor ignored. Callers answer `Undetermined`
    /// while this is non-empty.
    unplaced: Vec<usize>,
}

/// Whether `rec` belongs to the current evidence epoch: recorded against
/// `fingerprint` under the ratification head `ratified_head`.
fn in_epoch(rec: &Record, fingerprint: &str, ratified_head: &str) -> bool {
    rec.fingerprint == fingerprint && rec.ratified_head.as_deref() == Some(ratified_head)
}

/// How record `i` counts: `Some(None)` current epoch, `Some(Some(r_old))`
/// carried over from the ratification at `r_old` (a RED the current
/// ratification lists, still exactly the record it listed), `None` not at all.
fn counting<'a>(
    i: usize,
    rec: &Record,
    fingerprint: &str,
    ratified_head: &str,
    carried: &'a [crate::change::CarriedRec],
) -> Option<Option<&'a str>> {
    if in_epoch(rec, fingerprint, ratified_head) {
        return Some(None);
    }
    if rec.kind != Kind::Red {
        return None;
    }
    carried
        .iter()
        .find(|c| {
            c.index == i
                && c.req == rec.req
                && c.fingerprint == rec.fingerprint
                && rec.ratified_head.as_deref() == Some(c.ratified_head.as_str())
        })
        .map(|c| Some(c.ratified_head.as_str()))
}

/// Evaluate `ledger` for `reqs` in the evidence epoch (`fingerprint`,
/// `ratified_head`). Records of another fingerprint or another ratification
/// head are stale (counted in `stale`); current-fingerprint records without a
/// `ratified_head` are listed in `unplaced`. A counted record that recording
/// would never have written — a requirement outside the spec, a GREEN without
/// an earlier RED of the same `CMD`, a PASS after a RED of its requirement —
/// makes the ledger inconsistent: `Undetermined`.
#[track_caller]
fn evaluate(
    reqs: &[String],
    ledger: &Ledger,
    fingerprint: &str,
    ratified_head: &str,
    carried: &[crate::change::CarriedRec],
    platform_reqs: &BTreeSet<String>,
    guards: &BTreeSet<String>,
) -> Determination<Evaluation> {
    let mut accs: Vec<Acc> = reqs.iter().map(|_| Acc::default()).collect();
    let mut records: Vec<Vec<RecordAt>> = reqs.iter().map(|_| Vec::new()).collect();
    let mut stale = 0usize;
    let mut unplaced = Vec::new();
    for (i, rec) in ledger.records.iter().enumerate() {
        if rec.fingerprint == fingerprint && rec.ratified_head.is_none() {
            unplaced.push(i);
            continue;
        }
        let Some(how) = counting(i, rec, fingerprint, ratified_head, carried) else {
            stale += 1;
            continue;
        };
        if transfer::uncounted_unknown_os(rec, platform_reqs) {
            continue; // fde-t22 R1: os unknown never completes a `platforms` requirement
        }
        let Some(idx) = reqs.iter().position(|r| *r == rec.req) else {
            return Determination::undetermined(format!(
                "evidence ledger is inconsistent: record #{i} names requirement {:?}, \
                 which is not in the ratified spec",
                rec.req
            ));
        };
        let (Some(acc), Some(at)) = (accs.get_mut(idx), records.get_mut(idx)) else {
            return Determination::undetermined(format!(
                "evidence ledger evaluation lost requirement {:?}",
                rec.req
            ));
        };
        at.push(RecordAt {
            index: i,
            kind: rec.kind,
            head: rec.head.clone(),
            dirty: rec.dirty,
            carried_from: how.map(str::to_string),
            os: rec.os.clone(),
            imported: rec.imported_from.clone(),
        });
        match rec.kind {
            Kind::Red => {
                acc.red_cmds.insert(rec.cmd.clone());
                push_unique(&mut acc.open, &rec.cmd);
            }
            Kind::Green => {
                if !acc.red_cmds.contains(&rec.cmd) {
                    return Determination::undetermined(format!(
                        "evidence ledger is inconsistent: record #{i} is a GREEN for {} \
                         without an earlier RED of the same command",
                        rec.req
                    ));
                }
                acc.open.retain(|c| *c != rec.cmd);
                push_unique(&mut acc.greens, &rec.cmd);
            }
            Kind::Pass => {
                if !acc.red_cmds.is_empty() {
                    return Determination::undetermined(format!(
                        "evidence ledger is inconsistent: record #{i} is a PASS for {} \
                         after a RED of that requirement",
                        rec.req
                    ));
                }
                push_unique(&mut acc.passes, &rec.cmd);
            }
        }
    }
    let states = reqs
        .iter()
        .zip(accs)
        .map(|(id, acc)| {
            let st = if !acc.open.is_empty() {
                ReqState::Unresolved { open: acc.open }
            } else if !acc.greens.is_empty() {
                ReqState::GreenAfterRed { cmds: acc.greens }
            } else if !acc.passes.is_empty() && guards.contains(id) {
                ReqState::GuardPass { cmds: acc.passes }
            } else if !acc.passes.is_empty() {
                ReqState::Pass { cmds: acc.passes }
            } else {
                ReqState::Unmeasured
            };
            (id.clone(), st)
        })
        .collect();
    Determination::known(Evaluation {
        states,
        records,
        stale,
        unplaced,
    })
}

/// `Undetermined` when `ev` holds current-fingerprint records without a
/// `ratified_head`: no epoch is guessed for them.
#[track_caller]
fn require_placed(ev: &Evaluation) -> Determination<()> {
    if ev.unplaced.is_empty() {
        return Determination::known(());
    }
    let list: Vec<String> = ev.unplaced.iter().map(|i| format!("#{i}")).collect();
    Determination::undetermined(format!(
        "evidence record(s) {} match the ratified spec fingerprint but were written by an \
         earlier fde without the ratification HEAD (ratified_head), so it cannot be decided \
         whether they belong to the current ratification; no epoch is guessed. A human must \
         decide what to do with the ledger (e.g. drop the target state and re-begin)",
        list.join(", ")
    ))
}

/// The ratified spec of `target` and its requirement ids, or the verdict to
/// return instead (`Violation` for a determined "not ratified").
fn ratified(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Result<(RatifiedSpec, Vec<String>), Verdict> {
    forward::ratified_with(target, state_dir, false)
}

/// The recorded ratification head and dirty flag of `spec`. A legacy
/// ratification has none: `Undetermined`, asking the human to re-ratify.
#[track_caller]
fn ratification_head(spec: &RatifiedSpec) -> Determination<(String, bool)> {
    match &spec.provenance {
        Provenance::Recorded { head, dirty } => Determination::known((head.clone(), *dirty)),
        Provenance::Legacy => Determination::undetermined(format!(
            "the ratification of {} was written by an earlier fde without the target HEAD \
             commit, so evidence cannot be placed on the ratified history; a human must \
             re-ratify it (`fde ratify`) to record the HEAD",
            spec.path.display()
        )),
    }
}

/// `Known(())` when `ancestor` is an ancestor of, or equal to, `descendant`;
/// `Undetermined` (with `what` and both commits named) when it is not or the
/// comparison failed.
#[track_caller]
fn require_ancestor(
    ancestor: &str,
    descendant: &str,
    root: &Path,
    what: &str,
    mk: crate::git::GitCmd,
) -> Determination<()> {
    match crate::git::is_ancestor_with(ancestor, descendant, root, mk) {
        Determination::Known(true) => Determination::known(()),
        Determination::Known(false) => Determination::undetermined(format!(
            "{what}: commit {ancestor} is not an ancestor of (or equal to) commit {descendant} \
             in {} (HEAD reset, switched to another branch, or history rewritten); only forward \
             history from the ratified commit counts",
            root.display()
        )),
        Determination::Undetermined(why) => Determination::undetermined(format!(
            "{what}: cannot decide whether commit {ancestor} is an ancestor of commit \
             {descendant} in {}: {}",
            root.display(),
            why.as_str()
        )),
    }
}

/// Observe the current target HEAD and require the ratification head `r` to
/// be an ancestor of, or equal to, it. `Known(head)` only then.
#[track_caller]
fn head_on_ratified_line(r: &str, root: &Path, mk: crate::git::GitCmd) -> Determination<String> {
    let c = match crate::git::head_with(root, mk) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => {
            return Determination::undetermined(format!(
                "the current target HEAD cannot be determined: {}",
                why.as_str()
            ))
        }
    };
    match require_ancestor(
        r,
        &c,
        root,
        &format!("the current target HEAD {c} is off the ratified history (ratified at {r})"),
        mk,
    ) {
        Determination::Known(()) => Determination::known(c),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// The commits a judged ledger sits on: the ratification head (and whether
/// the tree was dirty then) and the current target HEAD.
struct History {
    ratified: String,
    ratified_dirty: bool,
    current: String,
}

/// Apply the history rule (module docs, "History") to an evaluated ledger:
/// no current-fingerprint record without `ratified_head`, `R <= C` and
/// `R <= H <= C` for every counted record. Any violation or failure to
/// compare is `Undetermined`.
#[track_caller]
fn check_history(
    target: &ResolvedTarget,
    spec: &RatifiedSpec,
    ev: &Evaluation,
    mk: crate::git::GitCmd,
) -> Determination<History> {
    let (r, r_dirty) = match ratification_head(spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if let Determination::Undetermined(why) = require_placed(ev) {
        return Determination::Undetermined(why);
    }
    let c = match head_on_ratified_line(&r, &target.root, mk) {
        Determination::Known(c) => c,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let mut checked: BTreeSet<String> = BTreeSet::new();
    for ((id, _), recs) in ev.states.iter().zip(&ev.records) {
        for rec in recs {
            let Some(h) = &rec.head else {
                return Determination::undetermined(format!(
                    "evidence record #{} ({} for {id}) carries no target HEAD, so it cannot be \
                     placed on the ratified history",
                    rec.index,
                    rec.kind.label()
                ));
            };
            let lower = rec.carried_from.as_deref().unwrap_or(r.as_str());
            if !checked.insert(format!("{lower} {h}")) {
                continue;
            }
            let what = format!(
                "evidence record #{} ({} for {id}) at {h} is off the ratified history \
                 (ratified at {r}, current HEAD {c})",
                rec.index,
                rec.kind.label()
            );
            for (a, b) in [(lower, h.as_str()), (h.as_str(), c.as_str())] {
                if let Determination::Undetermined(why) =
                    require_ancestor(a, b, &target.root, &what, mk)
                {
                    return Determination::Undetermined(why);
                }
            }
        }
    }
    Determination::known(History {
        ratified: r,
        ratified_dirty: r_dirty,
        current: c,
    })
}

/// The macOS sandbox launcher every evidence `CMD` runs under.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// Upper bound on the preflight probe (`sandbox-exec -p PROFILE /usr/bin/true`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const PROBE_TIMEOUT: Duration = Duration::from_secs(60);

/// One writable entry of the confinement allow-set.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Writable {
    /// Exactly this path (`(literal "...")`).
    Literal(PathBuf),
    /// This path and everything below it (`(subpath "...")`).
    Subpath(PathBuf),
}

/// An environment path variable: unset and empty are both "not present". A
/// relative value is taken relative to the target root (the `CMD`'s cwd,
/// where cargo would resolve it too). The result is canonicalized leniently
/// (the longest existing prefix symlink-resolved) because the sandbox matches
/// real paths (`/tmp` and `/var` are symlinks to `/private/...` on macOS).
#[track_caller]
fn env_path(
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    key: &str,
    root: &Path,
) -> Determination<Option<PathBuf>> {
    let Some(v) = env(key).filter(|v| !v.is_empty()) else {
        return Determination::known(None);
    };
    let p = PathBuf::from(v);
    let abs = if p.is_absolute() { p } else { root.join(p) };
    match crate::gate::canonical_lenient(&abs) {
        Determination::Known(c) => Determination::known(Some(c)),
        Determination::Undetermined(why) => Determination::undetermined(format!(
            "${key} ({}) cannot be resolved for the evidence CMD write allow-set: {}",
            abs.display(),
            why.as_str()
        )),
    }
}

/// The write allow-set for one evidence `CMD` (spec fde-evidence-confine R1):
/// the target root, the private TMPDIR, `/dev/null`, `/dev/tty`,
/// `$CARGO_TARGET_DIR` when set, `$CARGO_HOME/{registry,git}` (else
/// `$HOME/.cargo/{registry,git}`) and `$RUSTUP_HOME` (else `$HOME/.rustup`).
/// Entries whose variables are absent are left out (fewer writes, never
/// more). A path that cannot be resolved is `Undetermined`.
#[track_caller]
fn allow_set(
    root: &Path,
    private_tmp: &Path,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Determination<Vec<Writable>> {
    let canon = |p: &Path, what: &str| -> Determination<PathBuf> {
        match p.canonicalize() {
            Ok(c) => Determination::known(c),
            Err(e) => Determination::undetermined(format!(
                "the {what} {} cannot be canonicalized for the evidence CMD write allow-set: {e}",
                p.display()
            )),
        }
    };
    let mut set = Vec::new();
    for (p, what) in [(root, "target root"), (private_tmp, "private TMPDIR")] {
        match canon(p, what) {
            Determination::Known(c) => set.push(Writable::Subpath(c)),
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        }
    }
    set.push(Writable::Literal(PathBuf::from("/dev/null")));
    set.push(Writable::Literal(PathBuf::from("/dev/tty")));
    let var = |key: &str| env_path(env, key, root);
    let home = match var("HOME") {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match var("CARGO_TARGET_DIR") {
        Determination::Known(Some(t)) => set.push(Writable::Subpath(t)),
        Determination::Known(None) => {}
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    let cargo_home = match var("CARGO_HOME") {
        Determination::Known(Some(c)) => Some(c),
        Determination::Known(None) => home.as_ref().map(|h| h.join(".cargo")),
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if let Some(c) = cargo_home {
        set.push(Writable::Subpath(c.join("registry")));
        set.push(Writable::Subpath(c.join("git")));
    }
    match var("RUSTUP_HOME") {
        Determination::Known(Some(r)) => set.push(Writable::Subpath(r)),
        Determination::Known(None) => {
            if let Some(h) = &home {
                set.push(Writable::Subpath(h.join(".rustup")));
            }
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    }
    Determination::known(set)
}

/// `p` as an SBPL string literal (`"` and `\` escaped). A path that is not
/// UTF-8 or holds a control character is `Undetermined`: it cannot be written
/// into the profile without guessing.
#[track_caller]
fn sbpl_string(p: &Path) -> Determination<String> {
    let Some(s) = p.to_str() else {
        return Determination::undetermined(format!(
            "path {} is not UTF-8 and cannot be written into the sandbox profile",
            p.display()
        ));
    };
    if s.chars().any(char::is_control) {
        return Determination::undetermined(format!(
            "path {s:?} holds a control character and cannot be written into the sandbox profile"
        ));
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    Determination::known(out)
}

/// The sandbox profile for `set`: everything allowed except file writes,
/// which are denied and then re-allowed for exactly the entries of `set`
/// (later SBPL rules win). Reads and network are not restricted.
#[track_caller]
fn profile(set: &[Writable]) -> Determination<String> {
    let mut p = String::from("(version 1)\n(allow default)\n(deny file-write*)\n");
    for w in set {
        let (filter, path) = match w {
            Writable::Literal(path) => ("literal", path),
            Writable::Subpath(path) => ("subpath", path),
        };
        match sbpl_string(path) {
            Determination::Known(s) => {
                p.push_str(&format!("(allow file-write* ({filter} {s}))\n"));
            }
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        }
    }
    Determination::known(p)
}

/// The sandbox-exec binary to run. Tests may point it elsewhere through
/// [`seam`]; a release build has no override (spec R8).
///
/// Second override, `FDE_TEST_SANDBOX_EXEC`: test feature only
/// (`test-grant-dir`); it bypasses confinement for the nested CMD. When set
/// and non-empty its value is the sandbox-exec program for both the preflight
/// and the CMD, so integration tests can run nested inside an outer
/// `fde evidence` sandbox. The default build has no such code path.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn sandbox_exec_path() -> PathBuf {
    #[cfg(test)]
    if let Some(p) = seam::SANDBOX_EXEC.with(|c| c.borrow().clone()) {
        return p;
    }
    #[cfg(feature = "test-grant-dir")]
    if let Some(p) = std::env::var_os("FDE_TEST_SANDBOX_EXEC") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    PathBuf::from(SANDBOX_EXEC)
}

/// The profile to load: the generated one. Tests may replace it through
/// [`seam`]; a release build has no override (spec R8).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn effective_profile(generated: String) -> String {
    #[cfg(test)]
    if let Some(p) = seam::PROFILE.with(|c| c.borrow().clone()) {
        return p;
    }
    generated
}
/// Run `cmd` at the target root, confined (spec fde-evidence-confine): a
/// private TMPDIR is created, the write allow-set profile generated, the
/// preflight probe `sandbox-exec -p PROFILE /usr/bin/true` run, and only
/// when it exits 0 `cmd` runs as `sandbox-exec -p PROFILE /bin/sh -c CMD`
/// with `TMPDIR` = the private dir. The private dir is removed afterwards;
/// a failed removal is a stderr warning and changes nothing else.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[track_caller]
fn run_confined(
    cmd: &str,
    root: &Path,
    extra: &[PathBuf],
    smoke: Option<Duration>,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Determination<boundary::CommandOutput> {
    let private = match make_private_tmp() {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    #[cfg(target_os = "linux")]
    let out = run_in_bwrap(cmd, root, &private, extra, smoke, env);
    #[cfg(not(target_os = "linux"))]
    let out = run_in_sandbox(cmd, root, &private, extra, smoke, env);
    if let Err(e) = remove_private_tmp(&private) {
        warn(&format!(
            "could not remove the private TMPDIR {} of the evidence CMD: {e}",
            private.display()
        ));
    }
    out
}

/// macOS sandbox-exec confinement (split out to keep this file under the
/// file-growth cap).
mod macos_sandbox;
#[cfg_attr(not(target_os = "macos"), allow(unused_imports))]
use macos_sandbox::run_in_sandbox;

/// Linux bubblewrap confinement (split out to keep this file under the
/// file-growth cap).
#[cfg(target_os = "linux")]
mod bwrap;
#[cfg(target_os = "linux")]
use bwrap::run_in_bwrap;

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[track_caller]
fn confined(
    cmd: &str,
    root: &Path,
    extra: &[PathBuf],
    smoke: Option<Duration>,
) -> Determination<boundary::CommandOutput> {
    forward::harness_guard(|| run_confined(cmd, root, extra, smoke, &|k| std::env::var_os(k)))
}

/// Neither macOS nor Linux: there is no confinement launcher, so `cmd` is not
/// run. This path is compile-checked only; it has not been observed running.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[track_caller]
fn confined(
    cmd: &str,
    _root: &Path,
    _extra: &[PathBuf],
    _smoke: Option<Duration>,
) -> Determination<boundary::CommandOutput> {
    Determination::undetermined(format!(
        "the evidence CMD {cmd:?} was not run: its write confinement needs macOS \
         sandbox-exec or Linux bubblewrap, and this host is neither"
    ))
}

/// Run `cmd` at the target root under the write confinement (module docs,
/// step 6). `Known(output)` only for a process that ran to completion with an
/// exit code other than 126/127. A refusal by the confinement — the private
/// TMPDIR or the profile cannot be made, sandbox-exec is missing or cannot be
/// spawned, the preflight probe exits non-zero, or the host is neither macOS
/// nor Linux — is `Undetermined` and `cmd` is not run (Linux: bwrap instead of
/// sandbox-exec, see the module docs).
#[track_caller]
fn run_cmd(
    cmd: &str,
    root: &Path,
    extra: &[PathBuf],
    smoke: Option<Duration>,
) -> Determination<boundary::CommandOutput> {
    let out = match confined(cmd, root, extra, smoke) {
        Determination::Known(o) => o,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if matches!(out.code(), 126 | 127) {
        let tail = forward::one_line(&out.stderr().chars().take(400).collect::<String>());
        return Determination::undetermined(format!(
            "the shell could not execute {cmd:?} (exit {}); nothing was tested. stderr: {}",
            out.code(),
            if tail.is_empty() { "<empty>" } else { &tail }
        ));
    }
    Determination::known(out)
}

/// Run `cmd` for requirement `req` and record the observation of kind `kind`
/// in `target`'s ledger under `state_dir` (see the module docs for the order
/// of checks).
///
/// * `Clean` — the observation matched `kind` and was written.
/// * `Violation` — a determined refusal: not ratified (incl. spec changed),
///   `req` not in the ratified spec, empty `cmd`, state dir inside the target,
///   unmet precondition, or the exit status contradicts `kind`. Nothing is
///   recorded.
/// * `Undetermined` — store/spec/ledger unreadable or corrupt, a
///   current-fingerprint record without `ratified_head`, a legacy
///   ratification without a recorded HEAD, a target HEAD that cannot be
///   observed or is not a descendant of (or equal to) the ratification head,
///   a dirty flag that cannot be observed, the write confinement refused
///   (module docs, step 6: no sandbox-exec, the preflight probe failed, not
///   macOS), `cmd` could not be run to an exit code, or the target HEAD changed while `cmd` ran (or cannot be observed
///   after it; checked before the exit status). Nothing is recorded.
#[track_caller]
pub fn record(
    kind: Kind,
    req: &str,
    cmd: &str,
    target: &ResolvedTarget,
    state_dir: &Path,
    author: Option<&str>,
    tdd_task: Option<&str>,
) -> Verdict {
    // fde-t16 R4: `--tdd-task` belongs to GREEN only; refused before CMD runs.
    if let Some(v) = tdd_oracle::reject_non_green(kind, tdd_task, req) {
        return v;
    }
    // An empty/whitespace author cannot be compared: undeterminable, refused
    // before anything runs or is recorded.
    if let Some(a) = author {
        if a.trim().is_empty() {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: --author is empty; the author cannot be determined",
                kind.label()
            ));
        }
    }
    let (spec, reqs) = match forward::ratified_with(target, state_dir, true) {
        Ok(x) => x,
        Err(v) => return v,
    };
    let (ratified_head, _) = match ratification_head(&spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let plat = match transfer::platform_reqs(&spec) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let (guards, smokes) = match crate::kind::kinds_of(&spec.path, &spec.bytes) {
        Determination::Known(k) => (k.guards, k.smokes),
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    if let Determination::Undetermined(why) =
        head_on_ratified_line(&ratified_head, &target.root, path_git)
    {
        return Verdict::undetermined(format!(
            "{} not recorded for {req}: {}",
            kind.label(),
            why.as_str()
        ));
    }
    if let Some(v) = forward::refuse_req(req, &spec, &reqs) {
        return v;
    }
    if cmd.trim().is_empty() {
        return Verdict::violation("refused: --cmd is empty; there is nothing to observe");
    }
    match ratify::state_outside_target(target, state_dir) {
        Verdict::Clean(_) => {}
        other => return other,
    }
    if let Some(v) = crate::claims::evidence_holder_check(target, state_dir, req) {
        return v;
    }
    let path = ledger_path(target, state_dir);
    let ledger = match read_ledger(&path) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    match evaluate(
        &reqs,
        &ledger,
        &spec.fingerprint,
        &ratified_head,
        &spec.carried,
        &plat,
        &guards,
    ) {
        Determination::Known(ev) => {
            if let Determination::Undetermined(why) = require_placed(&ev) {
                return why.into_verdict();
            }
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    }
    // N5 / R4: the target's `[env]` is validated first (its refusal keeps the N4
    // prefix), then `[sandbox]`: extra_write_paths, the outside detection of
    // CMD, and the delegated-epoch rule. Any failure runs no CMD and records
    // nothing; an unreadable config is a refusal, never "no config".
    if let Err(r) = crate::env_run::load(state_dir, &target.state_key) {
        eprintln!("{} {}", crate::env_run::PREFIX, r.0);
        return Verdict::undetermined(format!(
            "{} not recorded for {req}: the environment is not ready; the command was not run",
            kind.label()
        ));
    }
    let sandbox = match crate::sandbox_cfg::load(state_dir, &target.state_key) {
        Ok(c) => c,
        Err(r) => {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: the sandbox config is unusable: {}",
                kind.label(),
                r.0
            ))
        }
    };
    let extra_paths = match sandbox.resolve_write_paths(state_dir, &ratified_head, &target.root) {
        Ok(p) => p,
        Err(r) => {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: {}; the command was not run",
                kind.label(),
                r.0
            ))
        }
    };
    let confinement = sandbox.detect(cmd);
    if spec.delegated.is_some()
        && (confinement == crate::sandbox_cfg::Confinement::Outside || sandbox.has_env())
        && !sandbox.any_allow_delegated()
    {
        return Verdict::undetermined(format!(
            "{} not recorded for {req}: this ratification was delegated and the command (or the \
             target's [env]) can write outside the confinement, but target.toml has no \
             `allow_delegated = true` ([env] or [sandbox]) set by a human; the command was not run",
            kind.label()
        ));
    }

    if let Some(why) = precondition_unmet(
        kind,
        req,
        cmd,
        &ledger,
        &spec.fingerprint,
        &ratified_head,
        &spec.carried,
        author,
        &plat,
    ) {
        return Verdict::violation(why);
    }

    // N4: bring the target's environment up (outside the confinement) after the
    // evidence preconditions (ratification / requirement / ledger checks and the
    // RED->GREEN order check above), before observing HEAD/dirty (spec
    // fde-n456 R1). A refusal runs no CMD and records no evidence.
    if let Err(r) = crate::env_run::before_cmd(
        &kind.label().to_lowercase(),
        req,
        &target.root,
        state_dir,
        &target.state_key,
    ) {
        eprintln!("{} {}", crate::env_run::PREFIX, r.0);
        return Verdict::undetermined(format!(
            "{} not recorded for {req}: the environment is not ready; the command was not run",
            kind.label()
        ));
    }

    // Provenance of this record: observed immediately before CMD runs, so it
    // describes the tree CMD ran on (not what CMD left behind).
    let head = match head_on_ratified_line(&ratified_head, &target.root, path_git) {
        Determination::Known(h) => h,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: {}",
                kind.label(),
                why.as_str()
            ))
        }
    };
    let dirty = match crate::git::is_dirty(&target.root) {
        Determination::Known(d) => d,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: whether the target work tree is dirty cannot be \
                 determined: {}",
                kind.label(),
                why.as_str()
            ))
        }
    };

    // R5: this run's record lives exactly as long as the CMD (guard drop).
    let _run_record = match crate::barrier::RunRecord::create(state_dir, &target.state_key) {
        Determination::Known(r) => r,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let out = match run_cmd(
        cmd,
        &target.root,
        &extra_paths,
        smokes.get(req).map(|n| Duration::from_secs(*n)),
    ) {
        Determination::Known(o) => o,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    // The record's `head` must describe the tree the CMD's result belongs
    // to: any HEAD movement while CMD ran (back, forward, or unobservable) is
    // refused before the exit status is looked at (user ruling 2026-11-04;
    // forward movement too, see the module docs, step 7).
    match crate::git::head(&target.root) {
        Determination::Known(after) if after == head => {}
        Determination::Known(after) => {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: the target HEAD changed while the command ran \
                 (before {head}, after {after}); the result cannot be placed on one commit, so \
                 nothing is recorded. Run a CMD that does not move HEAD",
                kind.label()
            ))
        }
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "{} not recorded for {req}: the target HEAD cannot be observed after the command \
                 ran (before it was {head}), so it cannot be shown that HEAD did not change while \
                 the command ran: {}",
                kind.label(),
                why.as_str()
            ))
        }
    }
    let code = out.code();
    let matches_kind = match kind {
        Kind::Red => code != 0,
        Kind::Green | Kind::Pass => code == 0,
    };
    if !matches_kind {
        forward::forward_cmd_output(&out);
        let want = match kind {
            Kind::Red => "a non-zero exit",
            Kind::Green | Kind::Pass => "exit 0",
        };
        return Verdict::violation(format!(
            "{} not recorded for {req}: {cmd:?} exited {code}, but {} needs {want}; the tail of \
             its output is forwarded above",
            kind.label(),
            kind.label()
        ));
    }
    if kind == Kind::Red && forward::names_read_only_fs(&out) {
        forward::forward_cmd_output(&out);
        return Verdict::undetermined(format!(
            "RED not recorded for {req}: {cmd:?} exited {code} and its output (tail forwarded \
             above) names a read-only file system, so it may have failed by writing outside what \
             the sandbox allows, which says nothing about the code; write under $TMPDIR (private \
             to each run) or inside the target instead"
        ));
    }
    if let Some(v) = tdd_oracle::gate(kind, tdd_task, &target.root, req) {
        return v;
    }

    // The spec may have changed while the command ran.
    match ratify::observe(target, state_dir) {
        Determination::Known(Observed::Ratified(now))
            if now.fingerprint == spec.fingerprint && now.provenance == spec.provenance => {}
        Determination::Known(_) => {
            return Verdict::violation(format!(
                "{} not recorded for {req}: the ratification of {} changed while the command ran",
                kind.label(),
                spec.path.display()
            ))
        }
        Determination::Undetermined(why) => return why.into_verdict(),
    }
    // R2: the authoritative read-modify-write of the ledger runs under
    // `evidence.lock` (taken before the read, released after the write and
    // the streak reset). It is not held while CMD runs.
    let lock_path = state::target_dir(state_dir, &target.state_key).join("evidence.lock");
    let locked = state::locked_update(&lock_path, state::LOCK_BOUND, || {
        let mut ledger = match read_ledger(&path) {
            Determination::Known(l) => l,
            Determination::Undetermined(why) => return Determination::known(why.into_verdict()),
        };
        match evaluate(
            &reqs,
            &ledger,
            &spec.fingerprint,
            &ratified_head,
            &spec.carried,
            &plat,
            &guards,
        ) {
            Determination::Known(ev) => {
                if let Determination::Undetermined(why) = require_placed(&ev) {
                    return Determination::known(why.into_verdict());
                }
            }
            Determination::Undetermined(why) => return Determination::known(why.into_verdict()),
        }
        if let Some(why) = precondition_unmet(
            kind,
            req,
            cmd,
            &ledger,
            &spec.fingerprint,
            &ratified_head,
            &spec.carried,
            author,
            &plat,
        ) {
            return Determination::known(Verdict::violation(why));
        }
        ledger.records.push(Record {
            fingerprint: spec.fingerprint,
            req: req.to_owned(),
            kind,
            cmd: cmd.to_owned(),
            exit_code: code,
            head: Some(head),
            dirty: Some(dirty),
            ratified_head: Some(ratified_head),
            confinement: Some(confinement.as_str().to_owned()),
            author: author.map(|a| a.trim().to_owned()),
            tdd_task: tdd_oracle::row(kind, tdd_task),
            os: Some(std::env::consts::OS.to_owned()),
            recorded_at: Some(transfer::now_secs()),
            imported_from: None,
        });
        match state::write_json_atomic(&path, &ledger) {
            Determination::Known(()) => {
                if kind != Kind::Red {
                    // R3: a recorded success resets the classify counter of `req`.
                    crate::classify::reset_on_success(state_dir, &target.state_key, req);
                }
                Determination::known(Verdict::from_findings(Vec::new()))
            }
            Determination::Undetermined(why) => Determination::known(why.into_verdict()),
        }
    });
    match locked {
        Determination::Known(v) => v,
        Determination::Undetermined(why) => why.into_verdict(),
    }
}

/// The ratified spec, its requirements (non-empty) and their evaluation, or
/// the reason it cannot be determined. Unratified is `Undetermined` here:
/// there is no ratified requirement set to judge the evidence against.
#[track_caller]
fn evaluated(
    target: &ResolvedTarget,
    state_dir: &Path,
) -> Determination<(RatifiedSpec, Evaluation)> {
    let (spec, reqs) = match ratified(target, state_dir) {
        Ok(x) => x,
        Err(Verdict::Violation(why)) => {
            return Determination::undetermined(format!(
                "evidence cannot be judged: {}",
                why.as_str()
            ))
        }
        Err(Verdict::Undetermined(why)) => return Determination::Undetermined(why),
        Err(Verdict::Clean(_)) => {
            return Determination::undetermined(
                "evidence cannot be judged: the ratified spec could not be read",
            )
        }
    };
    if reqs.is_empty() {
        return Determination::undetermined(format!(
            "the ratified spec {} has no requirements; zero requirements cannot be complete",
            spec.path.display()
        ));
    }
    let (ratified_head, _) = match ratification_head(&spec) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let plat = match transfer::platform_reqs(&spec) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let guards = match crate::kind::guards_of(&spec.path, &spec.bytes) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let (ledger, unreadable) = match read_ledger_judging(&ledger_path(target, state_dir)) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match evaluate(
        &reqs,
        &ledger,
        &spec.fingerprint,
        &ratified_head,
        &spec.carried,
        &plat,
        &guards,
    ) {
        Determination::Known(mut ev) => {
            // The placeholders are not "records from an earlier ratification".
            ev.stale = ev.stale.saturating_sub(unreadable.len());
            for (req, why) in unreadable {
                match ev.states.iter_mut().find(|(id, _)| *id == req) {
                    Some((_, st)) => {
                        // The first reason of a requirement is kept.
                        if !matches!(st, ReqState::Undetermined { .. }) {
                            *st = ReqState::Undetermined { why };
                        }
                    }
                    None => {
                        return Determination::undetermined(format!(
                            "evidence ledger has an unreadable record for {req}, which the \
                             ratified spec does not define: {why}"
                        ))
                    }
                }
            }
            Determination::known((spec, ev))
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Check `target`'s ledger against its ratified spec.
///
/// * `Clean` — every requirement is complete (GREEN after RED; user ruling
///   2026-11-04: PASS-only is not complete).
/// * `Violation` — some requirement is unresolved, unmeasured or PASS-only
///   (named).
/// * `Undetermined` — not ratified (incl. spec changed), a spec with zero
///   requirements, an unreadable/corrupt/inconsistent ledger or store, or the
///   history rule (module docs, "History") violated or undecidable.
#[track_caller]
pub fn verify(target: &ResolvedTarget, state_dir: &Path) -> Verdict {
    let (spec, ev) = match evaluated(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    if let Determination::Undetermined(why) = check_history(target, &spec, &ev, path_git) {
        return why.into_verdict();
    }
    let (missing, env_line) = match envnote::missing_reasons(&spec, &ev) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let policy = match smokegate::policy(state_dir, &target.state_key, &spec) {
        Determination::Known(p) => p,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    let smoke = match smokegate::missing(&policy, &spec, &ev) {
        Determination::Known(m) => m,
        Determination::Undetermined(why) => return why.into_verdict(),
    };
    if missing.is_empty() && smoke.is_none() {
        return Verdict::from_findings(Vec::new());
    }
    let mut why = format!(
        "evidence incomplete for {}: {} of {} requirement(s) lack complete evidence: {}",
        target.root.display(),
        missing.len(),
        ev.states.len(),
        envnote::joined(&missing, &env_line)
    );
    if let Some(s) = smoke {
        why.push_str(&format!("\n{s}"));
    }
    Verdict::violation(why)
}

mod envnote;
mod ledger_read;
mod tdd_oracle;
mod witness;
use ledger_read::{read_ledger, read_ledger_judging};
pub use witness::{green_summary, red_witness};
mod baseline;
pub use baseline::record_baseline;
pub(crate) use baseline::{delivery_baseline, DeliveryBaseline};
mod progress;
pub(crate) use progress::last_record_at;
mod report;
mod smokegate;
pub use report::{report, report_with, Stopped};
pub use smokegate::{review_line, smoke_gap};
mod view;
pub(crate) use view::{delivery_view, delivery_view_with, View, ViewRecord};
mod carry;
pub(crate) use carry::{carry_select, epoch_record_count};
mod forward;
mod privtmp;
use privtmp::{make_private_tmp, remove_private_tmp, warn};
mod next;
mod precond;
use precond::precondition_unmet;
mod transfer;
pub use next::phases;
pub(crate) use transfer::section as imported_section;
pub use transfer::{export, import};

/// Test-only overrides of the confinement (spec R8: none of this exists in a
/// release build, so no env var or flag can change or skip the confinement).
#[cfg(test)]
mod seam {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    thread_local! {
        /// Replaces [`super::SANDBOX_EXEC`] for this thread.
        pub static SANDBOX_EXEC: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
        /// Replaces the generated profile for this thread.
        pub static PROFILE: RefCell<Option<String>> = const { RefCell::new(None) };
        /// Makes the private TMPDIR removal fail for this thread.
        pub static FAIL_REMOVE: Cell<bool> = const { Cell::new(false) };
        /// Every warning printed on this thread.
        pub static WARNINGS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }
}

#[cfg(test)]
mod holder_tests;

// Test assertions panic by design; production keeps the workspace deny.
#[cfg(test)]
#[allow(clippy::panic)]
mod confine_tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;
    use tempfile::TempDir;

    fn git(dir: &Path, args: &[&str]) {
        let mut c = Command::new("git");
        harness_core::git_env::scrub(&mut c);
        let out = c.current_dir(dir).args(args).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    /// A ratified target with requirement R1, its state dir, and the temp
    /// dirs keeping them alive.
    struct Fixture {
        _dirs: Vec<TempDir>,
        target: ResolvedTarget,
        state: PathBuf,
    }

    fn tmp(prefix: &str) -> (TempDir, PathBuf) {
        let d = tempfile::Builder::new().prefix(prefix).tempdir().unwrap();
        let p = d.path().canonicalize().unwrap();
        (d, p)
    }

    fn ratified() -> Fixture {
        let (rd, root) = tmp("fde-unit-target-");
        git(&root, &["init", "-q"]);
        git(&root, &["config", "user.name", "fde-test"]);
        git(&root, &["config", "user.email", "fde-test@example.invalid"]);
        git(&root, &["config", "commit.gpgsign", "false"]);
        fs::write(root.join("README.md"), "fixture\n").unwrap();
        git(&root, &["add", "README.md"]);
        git(&root, &["commit", "-q", "-m", "initial"]);
        let (sd, state) = tmp("fde-unit-state-");
        let (pd, spec_dir) = tmp("fde-unit-spec-");
        let spec = spec_dir.join("spec.toml");
        fs::write(
            &spec,
            "[spec]\nid = \"unit\"\n\n[[requirement]]\nid = \"R1\"\nstatement = \"s\"\n",
        )
        .unwrap();
        let target = match crate::target::resolve(Some(&root), &root) {
            Determination::Known(t) => t,
            Determination::Undetermined(why) => panic!("resolve: {}", why.as_str()),
        };
        assert!(matches!(
            ratify::begin(&target, &spec, &state),
            Verdict::Clean(_)
        ));
        assert!(matches!(
            ratify::ratify(&target, Some(&spec), &state),
            Verdict::Clean(_)
        ));
        Fixture {
            _dirs: vec![rd, sd, pd],
            target,
            state,
        }
    }

    impl Fixture {
        #[cfg(target_os = "macos")]
        fn root(&self) -> &Path {
            &self.target.root
        }
        fn ledger(&self) -> Option<Vec<u8>> {
            fs::read(ledger_path(&self.target, &self.state)).ok()
        }
        fn red(&self, cmd: &str) -> Verdict {
            record(Kind::Red, "R1", cmd, &self.target, &self.state, None, None)
        }
    }

    #[cfg(target_os = "macos")]
    fn reason(v: &Verdict) -> String {
        match v {
            Verdict::Undetermined(why) => why.as_str().to_owned(),
            other => panic!("expected Undetermined, got {other:?}"),
        }
    }

    /// A wrapper around the real sandbox-exec that logs, per invocation, the
    /// program it is asked to run (`$3`, after `-p PROFILE`), then execs it.
    #[cfg(target_os = "macos")]
    fn logging_sandbox_exec(dir: &Path) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt as _;
        let log = dir.join("sandbox-exec.log");
        let script = dir.join("sandbox-exec-wrapper");
        let body = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$3\" >> '{}'\nexec {SANDBOX_EXEC} \"$@\"\n",
            log.display()
        );
        fs::write(&script, body).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        (script, log)
    }

    fn reset_seam() {
        seam::SANDBOX_EXEC.with(|c| *c.borrow_mut() = None);
        seam::PROFILE.with(|c| *c.borrow_mut() = None);
        seam::FAIL_REMOVE.with(|c| c.set(false));
        seam::WARNINGS.with(|w| w.borrow_mut().clear());
    }

    /// R3: sandbox-exec missing -> Undetermined (exit 2), CMD not run,
    /// reason names sandbox-exec, ledger byte-identical.
    #[cfg(target_os = "macos")]
    #[test]
    fn missing_sandbox_exec_is_undetermined_and_records_nothing() {
        reset_seam();
        let f = ratified();
        assert!(matches!(f.red("false"), Verdict::Clean(_)));
        let before = f.ledger();
        assert!(before.is_some());
        seam::SANDBOX_EXEC.with(|c| *c.borrow_mut() = Some("/nonexistent/sandbox-exec".into()));
        let side = f.root().join("side-effect");
        let v = f.red(&format!("touch {} && false", side.display()));
        reset_seam();
        let why = reason(&v);
        assert!(why.contains("sandbox-exec"), "{why}");
        assert!(!side.exists(), "CMD ran without sandbox-exec");
        assert_eq!(f.ledger(), before, "ledger changed after a refusal");
        assert_eq!(crate::verdict_exit(v), 2);
    }

    /// R3: an invalid profile makes the probe exit 65; the CMD is not run.
    #[cfg(target_os = "macos")]
    #[test]
    fn probe_failure_exit_65_is_undetermined_and_cmd_not_run() {
        reset_seam();
        let f = ratified();
        let (_d, dir) = tmp("fde-unit-wrap-");
        let (wrapper, log) = logging_sandbox_exec(&dir);
        let before = f.ledger();
        seam::SANDBOX_EXEC.with(|c| *c.borrow_mut() = Some(wrapper));
        seam::PROFILE.with(|c| *c.borrow_mut() = Some("(version 1)(no-such-rule".into()));
        let side = f.root().join("side-effect");
        let v = f.red(&format!("touch {} && false", side.display()));
        reset_seam();
        let why = reason(&v);
        assert!(why.contains("exited 65"), "{why}");
        assert!(!side.exists());
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(calls, "/usr/bin/true\n", "only the probe may run");
        assert_eq!(f.ledger(), before);
        assert_eq!(crate::verdict_exit(v), 2);
    }

    /// R3: the probe runs before every CMD, not once per process.
    #[cfg(target_os = "macos")]
    #[test]
    fn probe_runs_before_every_cmd() {
        reset_seam();
        let f = ratified();
        let (_d, dir) = tmp("fde-unit-wrap-");
        let (wrapper, log) = logging_sandbox_exec(&dir);
        seam::SANDBOX_EXEC.with(|c| *c.borrow_mut() = Some(wrapper));
        let a = f.red("false");
        let b = f.red("exit 3");
        reset_seam();
        assert!(matches!(a, Verdict::Clean(_)), "{a:?}");
        assert!(matches!(b, Verdict::Clean(_)), "{b:?}");
        let calls = fs::read_to_string(&log).unwrap();
        assert_eq!(calls, "/usr/bin/true\n/bin/sh\n/usr/bin/true\n/bin/sh\n");
    }

    /// R7: a failed TMPDIR removal warns (naming the dir) and changes neither
    /// the verdict nor the record.
    #[test]
    fn tmpdir_removal_failure_only_warns() {
        reset_seam();
        let f = ratified();
        let ok = f.red("false");
        assert!(matches!(ok, Verdict::Clean(_)));
        assert!(seam::WARNINGS.with(|w| w.borrow().is_empty()));
        seam::FAIL_REMOVE.with(|c| c.set(true));
        let failed = f.red("false");
        seam::FAIL_REMOVE.with(|c| c.set(false));
        let warnings = seam::WARNINGS.with(|w| w.borrow().clone());
        reset_seam();
        assert!(matches!(failed, Verdict::Clean(_)), "{failed:?}");
        assert_eq!(crate::verdict_exit(ok), crate::verdict_exit(failed));
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        let w = &warnings[0];
        let dir = w
            .split_whitespace()
            .find(|t| t.contains("fde-evidence-"))
            .unwrap_or_else(|| panic!("warning names no dir: {w}"));
        let dir = PathBuf::from(dir);
        assert!(dir.is_dir(), "the dir the warning names: {w}");
        fs::remove_dir_all(&dir).unwrap();
        let ledger: Ledger = serde_json::from_slice(&f.ledger().unwrap()).unwrap();
        assert_eq!(ledger.records.len(), 2);
        // recorded_at is wall-clock secs (runs may straddle a second): bound it
        // separately, compare every other field exactly.
        let (mut a, mut b) = (ledger.records[0].clone(), ledger.records[1].clone());
        let (ta, tb) = (a.recorded_at.take(), b.recorded_at.take());
        let (ta, tb) = (ta.expect("recorded_at"), tb.expect("recorded_at"));
        assert!(ta.abs_diff(tb) <= 5, "recorded_at {ta} vs {tb}");
        assert_eq!(a, b);
    }

    fn env_of(pairs: Vec<(&'static str, PathBuf)>) -> impl Fn(&str) -> Option<OsString> {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.clone().into_os_string())
        }
    }

    /// R1/R2: deny file-write*, one allow per present entry, nothing else.
    #[test]
    fn profile_has_exactly_the_allow_set() {
        let (_a, root) = tmp("fde-unit-root-");
        let (_b, priv_tmp) = tmp("fde-unit-priv-");
        let (_c, ch) = tmp("fde-unit-cargo-");
        let (_d, rh) = tmp("fde-unit-rustup-");
        let (_e, td) = tmp("fde-unit-target-dir-");
        let (_f, home) = tmp("fde-unit-home-");
        let env = env_of(vec![
            ("HOME", home.clone()),
            ("CARGO_HOME", ch.clone()),
            ("RUSTUP_HOME", rh.clone()),
            ("CARGO_TARGET_DIR", td.clone()),
        ]);
        let set = match allow_set(&root, &priv_tmp, &env) {
            Determination::Known(s) => s,
            Determination::Undetermined(why) => panic!("{}", why.as_str()),
        };
        let p = match profile(&set) {
            Determination::Known(p) => p,
            Determination::Undetermined(why) => panic!("{}", why.as_str()),
        };
        let mut want = vec![
            format!("(allow file-write* (subpath \"{}\"))", root.display()),
            format!("(allow file-write* (subpath \"{}\"))", priv_tmp.display()),
            "(allow file-write* (literal \"/dev/null\"))".to_owned(),
            "(allow file-write* (literal \"/dev/tty\"))".to_owned(),
            format!("(allow file-write* (subpath \"{}\"))", td.display()),
            format!(
                "(allow file-write* (subpath \"{}/registry\"))",
                ch.display()
            ),
            format!("(allow file-write* (subpath \"{}/git\"))", ch.display()),
            format!("(allow file-write* (subpath \"{}\"))", rh.display()),
        ];
        let mut got: Vec<String> = p
            .lines()
            .filter(|l| l.starts_with("(allow file-write*"))
            .map(str::to_owned)
            .collect();
        want.sort();
        got.sort();
        assert_eq!(got, want, "{p}");
        let denies: Vec<&str> = p.lines().filter(|l| l.contains("deny")).collect();
        assert_eq!(denies, ["(deny file-write*)"], "{p}");
        assert!(!p.contains(&home.display().to_string()), "{p}");

        // Without CARGO_HOME / RUSTUP_HOME / CARGO_TARGET_DIR: the HOME fallbacks.
        let env = env_of(vec![("HOME", home.clone())]);
        let Determination::Known(set) = allow_set(&root, &priv_tmp, &env) else {
            panic!("allow_set");
        };
        assert_eq!(
            set[4..],
            [
                Writable::Subpath(home.join(".cargo/registry")),
                Writable::Subpath(home.join(".cargo/git")),
                Writable::Subpath(home.join(".rustup")),
            ]
        );
        // No HOME either: only the four fixed entries.
        let env = env_of(vec![]);
        let Determination::Known(set) = allow_set(&root, &priv_tmp, &env) else {
            panic!("allow_set");
        };
        assert_eq!(set.len(), 4);
    }

    #[test]
    fn sbpl_strings_escape_quote_and_backslash() {
        let Determination::Known(s) = sbpl_string(Path::new("/a\"b\\c")) else {
            panic!("sbpl_string");
        };
        assert_eq!(s, "\"/a\\\"b\\\\c\"");
        assert!(matches!(
            sbpl_string(Path::new("/a\nb")),
            Determination::Undetermined(_)
        ));
    }

    /// R1 under the real sandbox: cargo/rustup dirs and CARGO_TARGET_DIR are
    /// writable, $CARGO_HOME/bin, $HOME and the parent TMPDIR are not.
    #[test]
    fn real_sandbox_allows_exactly_the_cargo_dirs() {
        let (_a, root) = tmp("fde-unit-root-");
        let (_c, ch) = tmp("fde-unit-cargo-");
        let (_d, rh) = tmp("fde-unit-rustup-");
        let (_e, td) = tmp("fde-unit-target-dir-");
        for d in ["registry", "git", "bin"] {
            fs::create_dir_all(ch.join(d)).unwrap();
        }
        let env = env_of(vec![
            ("CARGO_HOME", ch.clone()),
            ("RUSTUP_HOME", rh.clone()),
            ("CARGO_TARGET_DIR", td.clone()),
        ]);
        let run = |cmd: &str| match run_confined(cmd, &root, &[], None, &env) {
            Determination::Known(o) => o.code(),
            Determination::Undetermined(why) => panic!("{}", why.as_str()),
        };
        let ok = format!(
            "touch {0}/registry/x {0}/git/x {1}/x {2}/x in-root && echo x > /dev/null",
            ch.display(),
            rh.display(),
            td.display()
        );
        assert_eq!(run(&ok), 0);
        assert!(root.join("in-root").exists());
        assert_ne!(run(&format!("touch {}/bin/x", ch.display())), 0);
        assert!(!ch.join("bin/x").exists());

        let (_h, home) = tmp("fde-unit-home-");
        fs::create_dir_all(home.join(".cargo/registry")).unwrap();
        fs::create_dir_all(home.join(".cargo/bin")).unwrap();
        let env = env_of(vec![("HOME", home.clone())]);
        let run = |cmd: &str| match run_confined(cmd, &root, &[], None, &env) {
            Determination::Known(o) => o.code(),
            Determination::Undetermined(why) => panic!("{}", why.as_str()),
        };
        assert_eq!(
            run(&format!("touch {}/.cargo/registry/x", home.display())),
            0
        );
        assert_ne!(run(&format!("touch {}/.cargo/bin/x", home.display())), 0);
        assert_ne!(run(&format!("touch {}/x", home.display())), 0);
        assert!(!home.join("x").exists());

        let parent = std::env::temp_dir().canonicalize().unwrap();
        let escaped = parent.join(format!("fde-unit-escape-{}", std::process::id()));
        assert_ne!(run(&format!("touch {}", escaped.display())), 0);
        assert!(!escaped.exists());
    }
}
