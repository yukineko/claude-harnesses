//! `backlog ask park` and the claim-order rules that read the ask store
//! (docs/specs/fde-multiplex.md §4.1, §4.2, §7 point 3).
//!
//! A *parked* task is one whose driver hit a question only a human can answer.
//! `ask park` records the question durably and only THEN releases the claim, so
//! a failed write leaves the claim exactly as it was (the work is never lost
//! between "released" and "recorded").
//!
//! Store: `~/.backlog/asks/<project-slug>/<task-id>-<nanos>.json`, one JSON
//! record per ask, `<project-slug>` being [`project_slug`] of the claim identity
//! (the same key the claim ledger uses). Fields:
//!
//! - `task_id`, `question` (verbatim), `status` = `"open"` | `"answered"`,
//!   `answer` (set by the PostToolUse hook, or by `ask apply-signed` after it
//!   verified an OpenSSH signature from a trusted key — never from unsigned
//!   input; spec §4.3, D10), `parked_by`, `parked_at`;
//! - optional `options` (`[{label, description}]`, from `ask park
//!   --options-file`) and `question_fp` (SHA-256 over question + options,
//!   what a remote human's signature must cover; spec §4.4);
//! - `consumed_at` (unix seconds): set by `next --claim` when it hands the
//!   answered task back out. The status stays `"answered"`; a record with
//!   `consumed_at` no longer earns resume priority, so one answer does not
//!   re-prioritise its task forever.
//!
//! Fail-closed: an ask store that cannot be read (IO error other than "never
//! created", unparseable record, unknown `status`) is NOT an empty store. It
//! refuses `next --claim` with a non-zero exit instead of silently claiming a
//! task that may be waiting on a human.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use clap::Subcommand;
use serde::{Deserialize, Serialize};

mod class_apply;
pub(crate) mod remote_answer;

use crate::claim_ledger::{self, ReleaseRefusal};
use crate::claim_recheck;
use crate::lock::project_slug;
use crate::store;
use crate::task::Task;

#[derive(Subcommand, Debug)]
pub enum AskAction {
    /// Record a question for a human and release this session's claim on the
    /// task. The claim is kept if the question could not be recorded.
    Park {
        /// The claimed task to park.
        #[arg(long)]
        task: String,
        /// File holding the question text (recorded verbatim).
        #[arg(long)]
        question_file: PathBuf,
        /// Optional JSON file `[{"label","description"}]` of the answers a
        /// remote human may pick; stored with a `question_fp` (spec §4.4).
        #[arg(long)]
        options_file: Option<PathBuf>,
    },
    /// Verify an OpenSSH-signed answer locally and, only if it verifies, mark
    /// the named open ask answered (remote-coordination R1, §4.3). Accepts
    /// only signed input, so it may be model-callable (spec D10).
    ApplySigned {
        /// JSON `{"payload": ..., "signature": ...}`.
        #[arg(long)]
        answer_file: PathBuf,
    },
    /// The read-only half of `apply-signed` (remote-coordination R9): the same
    /// verification, no state change; the exit status (0 = verifies) is the
    /// verdict. (`fde remote-apply` does not call it: fde verifies in-process
    /// with `harness_core::remote_sig`.)
    VerifySigned {
        /// JSON `{"payload": ..., "signature": ...}`.
        #[arg(long)]
        answer_file: PathBuf,
    },
}

const OPEN: &str = "open";
const ANSWERED: &str = "answered";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AskRecord {
    task_id: String,
    question: String,
    status: String,
    #[serde(default)]
    answer: Option<String>,
    #[serde(default)]
    parked_by: Option<String>,
    #[serde(default)]
    parked_at: i64,
    #[serde(default)]
    consumed_at: Option<i64>,
    /// Answers a remote human may pick (only when parked with `--options-file`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    options: Option<Vec<remote_answer::AskOption>>,
    /// SHA-256 over question + options (see [`remote_answer::question_fp`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    question_fp: Option<String>,
}

/// The project's ask directory under the machine-wide store
/// (`harness_core::remote_sig::asks_dir`, the ACCOUNT home, never `$HOME`):
/// park, the queue reader, consume and the signed-answer apply all share it.
fn asks_dir(identity: &str) -> Result<PathBuf> {
    Ok(machine_asks_dir()?.join(project_slug(identity)))
}

/// What the ask store says about the queue.
#[derive(Debug, Default)]
struct Plan {
    /// Tasks with an open ask: not claimable by anyone.
    open: HashSet<String>,
    /// Tasks with an answered, unconsumed ask, oldest record first.
    answered: Vec<String>,
}

/// Every record in `dir`. A directory that was never created is an empty
/// store; every other failure is an error (never an empty list).
fn load_records(dir: &Path) -> Result<Vec<(PathBuf, AskRecord)>> {
    let rd = match std::fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("read ask store {}", dir.display())),
    };
    let mut paths = Vec::new();
    for entry in rd {
        let path = entry
            .with_context(|| format!("read ask store entry in {}", dir.display()))?
            .path();
        if path.extension().is_some_and(|x| x == "json") && path.is_file() {
            paths.push(path);
        }
    }
    paths.sort();
    let mut out = Vec::new();
    for path in paths {
        let bytes = std::fs::read(&path).with_context(|| format!("read {}", path.display()))?;
        let rec: AskRecord = serde_json::from_slice(&bytes)
            .with_context(|| format!("ask record {} is not valid", path.display()))?;
        if rec.status != OPEN && rec.status != ANSWERED {
            bail!(
                "ask record {} has unknown status {:?}",
                path.display(),
                rec.status
            );
        }
        out.push((path, rec));
    }
    Ok(out)
}

fn load_plan(identity: &str) -> Result<Plan> {
    let mut plan = Plan::default();
    let recs = load_records(&asks_dir(identity)?)?;
    for (_, r) in &recs {
        if r.status == OPEN {
            plan.open.insert(r.task_id.clone());
        }
    }
    for (_, r) in &recs {
        if r.status == ANSWERED
            && r.consumed_at.is_none()
            && !plan.open.contains(&r.task_id)
            && !plan.answered.contains(&r.task_id)
        {
            plan.answered.push(r.task_id.clone());
        }
    }
    Ok(plan)
}

/// Write `value` to `path` via a temp file in the same directory + rename.
/// Ids with an open ask, and ids with an answered, unconsumed one.
pub(crate) fn queue_sets(identity: &str) -> Result<(HashSet<String>, Vec<String>)> {
    load_plan(identity).map(|p| (p.open, p.answered))
}

fn write_atomic(path: &Path, value: &serde_json::Value) -> Result<()> {
    let tmp = path.with_extension("tmp");
    let json = serde_json::to_vec_pretty(value)?;
    {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .with_context(|| format!("create {}", tmp.display()))?;
        f.write_all(&json)
            .with_context(|| format!("write {}", tmp.display()))?;
        f.sync_all()
            .with_context(|| format!("sync {}", tmp.display()))?;
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("publish {}", path.display()));
    }
    Ok(())
}

/// Mark every answered, unconsumed record of `task_id` consumed.
fn mark_consumed(identity: &str, task_id: &str) -> Result<()> {
    for (path, rec) in load_records(&asks_dir(identity)?)? {
        if rec.task_id == task_id && rec.status == ANSWERED && rec.consumed_at.is_none() {
            let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            v["consumed_at"] = serde_json::json!(store::now_unix());
            write_atomic(&path, &v)?;
        }
    }
    Ok(())
}

/// `next --claim [--id]` with the ask store applied (spec §4.1):
///
/// - a task with an open ask is never claimed; `--id` on one refuses;
/// - a task whose ask is answered (and not yet consumed) is tried BEFORE every
///   other pending task, then its ask is marked consumed;
/// - an unreadable ask store refuses (`Err`), it does not claim.
pub(crate) fn claim_rechecked(
    tasks_path: &Path,
    tag: Option<&str>,
    project: Option<&str>,
    identity: &str,
    session_id: Option<&str>,
    store_root: Option<&Path>,
    pick: (Option<&str>, Option<claim_recheck::BelowP1<'_>>),
) -> Result<Option<Task>> {
    // `pick` = (`--id` target, the want-promotion hook). An answered ask is
    // resumed without the hook (nothing is promoted on that call).
    let (only, below_p1) = pick;
    let plan = load_plan(identity).map_err(|e| {
        anyhow!(
            "backlog next --claim REFUSED to claim (this is NOT \"no pending tasks\" — nothing \
             was claimed): the ask store could not be read, so which tasks await a human is \
             undetermined: {e:#}"
        )
    })?;
    if let Some(id) = only {
        if plan.open.contains(id) {
            bail!(
                "backlog next --claim REFUSED: task {id} is awaiting a human answer (open ask); \
                 it is not claimable until answered"
            );
        }
    }
    let go = |only: Option<&str>, below_p1: Option<claim_recheck::BelowP1<'_>>| {
        claim_recheck::claim_rechecked_skipping(
            tasks_path,
            tag,
            project,
            identity,
            session_id,
            store_root,
            (only, &plan.open, below_p1),
        )
    };
    let claimed = match only {
        Some(_) => go(only, None)?,
        None => {
            let mut resumed = None;
            for id in &plan.answered {
                if let Some(t) = go(Some(id), None)? {
                    resumed = Some(t);
                    break;
                }
            }
            match resumed {
                Some(t) => Some(t),
                None => go(None, below_p1)?,
            }
        }
    };
    if let Some(t) = &claimed {
        if plan.answered.contains(&t.id) {
            // The claim already succeeded and must not be lost, so a failure to
            // mark the ask consumed is reported loudly, not turned into an error.
            if let Err(e) = mark_consumed(identity, &t.id) {
                eprintln!(
                    "backlog next --claim: WARNING: {} was claimed but its answered ask could \
                     not be marked consumed ({e:#}); it will be preferred again until it is",
                    t.id
                );
            }
        }
    }
    Ok(claimed)
}

/// Plain `next` (no `--claim`, a pure read) with the ask store applied exactly
/// as [`claim_rechecked`] applies it, but WITHOUT consuming anything: tasks
/// with an open ask are skipped, answered-unconsumed asks are tried first, and
/// an unreadable ask store refuses (`Err`) rather than reading as "no asks".
pub(crate) fn next_read(
    tasks_path: &Path,
    tag: Option<&str>,
    project: Option<&str>,
    identity: &str,
    leased: &HashSet<String>,
    store_root: Option<&Path>,
    only: Option<&str>,
) -> Result<Option<Task>> {
    let plan = load_plan(identity).map_err(|e| {
        anyhow!(
            "backlog next REFUSED (this is NOT \"no pending tasks\"): the ask store could not \
             be read, so which tasks await a human is undetermined: {e:#}"
        )
    })?;
    let mut base = leased.clone();
    base.extend(plan.open.iter().cloned());
    // Everything except `only` is excluded. An answered ask whose task is not
    // in this store simply yields no candidate (a load failure still errs).
    let pick = |only: &str| -> Result<Option<Task>> {
        let mut ex = base.clone();
        ex.extend(
            store::load(tasks_path)?
                .into_iter()
                .filter(|t| t.id != only)
                .map(|t| t.id),
        );
        claim_recheck::next_unfixed(tasks_path, tag, project, &ex, store_root)
    };
    if let Some(id) = only {
        if plan.open.contains(id) {
            return Ok(None);
        }
        // Unknown `--id` keeps the old refusal (all_ids_except errs).
        claim_recheck::all_ids_except(tasks_path, id)?;
        return pick(id);
    }
    for id in &plan.answered {
        if let Some(t) = pick(id)? {
            return Ok(Some(t));
        }
    }
    claim_recheck::next_unfixed(tasks_path, tag, project, &base, store_root)
}

pub(crate) fn dispatch(action: AskAction, identity: Result<String>) -> Result<()> {
    match action {
        AskAction::Park {
            task,
            question_file,
            options_file,
        } => park(identity, &task, &question_file, options_file.as_deref()),
        AskAction::ApplySigned { answer_file } => {
            // Signed input is verified against the machine-wide ask store;
            // the project identity plays no part in it.
            apply_signed_file(&answer_file)
        }
        AskAction::VerifySigned { answer_file } => {
            remote_answer::verify_signed(&machine_asks_dir()?, &answer_file)
        }
    }
}

/// The machine-wide ask store root (one subdirectory per project slug).
/// Resolved from the account home, never `$HOME` (review db30 G1).
pub(crate) fn machine_asks_dir() -> Result<PathBuf> {
    harness_core::remote_sig::asks_dir()
}

/// Verify and apply one signed answer file: the same in-process path as
/// `ask apply-signed` (also used by `remote sync`, R4).
pub(crate) fn apply_signed_file(answer_file: &Path) -> Result<()> {
    remote_answer::apply_signed(&machine_asks_dir()?, answer_file, write_atomic)
}

fn park(
    identity: Result<String>,
    id: &str,
    question_file: &Path,
    options_file: Option<&Path>,
) -> Result<()> {
    let refuse = |why: String| anyhow!("backlog ask park REFUSED for {id}: {why}");
    let identity = identity.map_err(|e| {
        refuse(format!(
            "the project identity could not be determined: {e:#}"
        ))
    })?;
    let session = std::env::var("CLAUDE_CODE_SESSION_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| {
            refuse("CLAUDE_CODE_SESSION_ID is unset or empty, so the claimant is unknown".into())
        })?;
    let question = std::fs::read_to_string(question_file)
        .map_err(|e| refuse(format!("question file {}: {e}", question_file.display())))?;
    if question.trim().is_empty() {
        return Err(refuse("the question is empty".into()));
    }
    let options = options_file
        .map(remote_answer::read_options)
        .transpose()
        .map_err(|e| refuse(format!("{e:#}")))?;
    let question_fp = options
        .as_deref()
        .map(|o| remote_answer::question_fp(&question, o));
    let dir = asks_dir(&identity).map_err(|e| refuse(format!("{e:#}")))?;
    let existing = load_records(&dir)
        .map_err(|e| refuse(format!("the ask store could not be read: {e:#}")))?;
    if existing
        .iter()
        .any(|(_, r)| r.task_id == id && r.status == OPEN)
    {
        return Err(refuse("the task already has an open ask".into()));
    }
    std::fs::create_dir_all(&dir)
        .map_err(|e| refuse(format!("ask store {} not writable: {e}", dir.display())))?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = dir.join(format!("{id}-{nanos}.json"));
    let rec = AskRecord {
        task_id: id.to_string(),
        question,
        status: OPEN.to_string(),
        answer: None,
        parked_by: Some(session.clone()),
        parked_at: store::now_unix(),
        consumed_at: None,
        options,
        question_fp,
    };
    let value = serde_json::to_value(&rec)?;
    // Record first: if this fails the claim is untouched.
    write_atomic(&path, &value)
        .map_err(|e| refuse(format!("the ask could not be recorded (claim kept): {e:#}")))?;
    if let Err(r) = claim_ledger::release_lease(&identity, id, &session, None) {
        let why = match r {
            ReleaseRefusal::NoLiveLease => "this task has no live lease".to_string(),
            ReleaseRefusal::OtherSession(h) => {
                format!("the lease is held by another session ({h})")
            }
            ReleaseRefusal::NoSessionId => "the lease holder cannot be determined".to_string(),
            ReleaseRefusal::Ledger(w) => format!("the claim ledger could not be updated: {w}"),
        };
        // Roll the record back so a task that is still claimed is not also parked.
        return Err(match std::fs::remove_file(&path) {
            Ok(()) => refuse(format!("{why}; no ask was left behind")),
            Err(e) => refuse(format!(
                "{why}; ALSO the just-written ask {} could not be removed ({e}) — delete it",
                path.display()
            )),
        });
    }
    println!("parked: {id} (ask recorded, claim released)");
    Ok(())
}
