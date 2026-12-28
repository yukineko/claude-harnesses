//! The machine-global, project-identity-keyed **claim ledger**: what makes
//! `backlog next --claim` mutually exclusive across CHECKOUTS, not merely
//! across processes sharing one store file (backlog 709ff549).
//!
//! # The defect this closes
//!
//! The store follows the checkout by design — `config::locate` walks up
//! to the nearest `.git` (a FILE in a linked worktree counts), so every
//! worktree owns `<worktree>/.backlog/tasks.toml`. That is deliberate and is
//! NOT changed here: CLAUDE.md §8 forbids a worktree writing the main tree's
//! tracked file, and the queue is meant to be an ordinary tracked file that
//! merges like any other.
//!
//! The claim's mutual exclusion, however, was keyed on the resolved STORE PATH
//! (`store::tasks_lock_path` = `<store>.lock`). Per-checkout store ⇒
//! per-checkout lock ⇒ two checkouts of the SAME project held two disjoint
//! locks over two disjoint (diverged) files, and both handed out the same task
//! id. The critical section was real; its SCOPE was wrong. Measured on this
//! machine 2026-08-10/11: 17 checkouts of `harness` holding
//! `.backlog/tasks.toml` at 10 distinct sizes.
//!
//! # The shape of the fix
//!
//! Identity, not location. A claim is now recorded in a ledger that lives
//! OUTSIDE every checkout — under `~/.backlog/claims/<project-slug>.json`,
//! where the slug is [`crate::lock::project_slug`], the SAME
//! project-identity hash the driver lock already uses, which normalizes a
//! linked worktree to its main working tree
//! (`store::canonical_project_id`). Two checkouts of one project therefore
//! read and write ONE ledger, whatever their stores say.
//!
//! ## The ledger is the ONLY place a claim lives (backlog f09db5ce)
//!
//! A claim used to be recorded here AND as `status = "claimed"` in the
//! checkout's tracked `.backlog/tasks.toml`, so every claim (and every
//! SessionStart stale-claim rescue) dirtied the git worktree it ran in. Now
//! the tracked store is never written by a claim: the lease is this ledger's
//! entry, and `claimed` is a DERIVED view — a pending row whose id has a LIVE
//! entry here (age < [`crate::store::CLAIM_STALE_SECS`]), or a failed row whose
//! live entry is newer than its `updated_at` (`store::derive_claimed`). `next
//! --claim`, plain `next` and `list` all consult the live leases. The ledger's
//! location is unchanged on purpose: older binaries still write it, and a
//! second location would split old and new claimers onto two ledgers.
//!
//! ## Lock order (never invert this)
//!
//!   1. the project-scoped ledger lock `~/.backlog/claims/<slug>.lock`
//!      (WIDE: every checkout of this project), then
//!   2. the per-store tasks-file lock `<store>.lock`
//!      (NARROW: this checkout only, still needed — it makes the candidate
//!      read consistent with this checkout's own `add`/`edit`/`mark_*`; the
//!      claim itself writes nothing to the store).
//!
//! Both are acquired in that order on every claim; nothing in this crate
//! acquires them the other way round. A new caller that needs both MUST take
//! the ledger lock first, or the two orders can deadlock against each other.
//!
//! ## Every undetermined condition REFUSES the claim
//!
//! Refusing is deliberately DISTINGUISHABLE from "the queue is empty": this
//! module returns `Determination<Option<Task>>`, and `main.rs` maps
//! `Undetermined` to a non-zero exit with the reason on stderr and nothing on
//! stdout (the same shape `guard_store_divergence` already uses), never to the
//! `no pending tasks` line. A driver that reads "nothing to do" when the truth
//! is "I could not tell whether this task is already being worked in another
//! checkout" is the exact fail-open CLAUDE.md §3 forbids. Undetermined here
//! covers: ledger directory not creatable, ledger lock not acquired
//! (contended/IO), ledger unreadable, ledger unparseable, ledger not writable,
//! and — one layer down, in `store::next_claim_with` — the tasks-file lock not
//! held. The project identity itself is resolved by `main.rs` BEFORE this
//! module is reached, and an unresolvable identity refuses there.
//!
//! ## What ages out, and why
//!
//! An entry stops excluding its task once its holder has not been observed
//! alive for [`crate::store::CLAIM_STALE_SECS`] (1h), so a task whose claimant
//! died is re-offered. Never ageing out would make such a task permanently
//! unclaimable in EVERY checkout, which is not "the restrictive side" but a
//! deadlock. Entries are kept (for a human reading the file) until
//! [`LEDGER_RETENTION_SECS`] past the same moment, then pruned on the next
//! write so the file stays bounded.
//!
//! "Last observed alive" is the newer of `claimed_at` and `heartbeat_at`
//! ([`last_alive`]), not `claimed_at` alone (backlog 486e83ca: by claim age
//! alone, a LIVE session working one task for more than an hour silently lost
//! its lease and a second session was handed the same task). `next --claim`
//! records the claiming session (`CLAUDE_CODE_SESSION_ID`) on the entry, and
//! `backlog driver heartbeat --session-id S` ([`refresh_leases`]) stamps
//! `heartbeat_at` on S's still-live entries. So a driver heartbeating within
//! the window keeps its claims, and a crashed one stops heartbeating and ages
//! out one window after its last heartbeat. An entry with no session id (an
//! older binary's, or a claim made outside a session) cannot be refreshed and
//! ages by `claimed_at` exactly as before. Both new fields are optional in the
//! file format, so older binaries keep reading and writing this ledger — but an
//! older binary that REWRITES it drops `heartbeat_at`, reverting those leases
//! to claim-age expiry (the pre-486e83ca behaviour). A malformed
//! `heartbeat_at` fails the whole parse and is refused like any unreadable
//! ledger; it is never read as "holder dead".

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use harness_core::config::base_dir;
use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};

use crate::store::{self, CLAIM_STALE_SECS};
use crate::task::{hashkey, Task};

/// How long a claim record is KEPT (not how long it excludes — that is
/// [`CLAIM_STALE_SECS`]). Long enough that a human can still see who took what
/// last week; short enough that the file cannot grow without bound.
const LEDGER_RETENTION_SECS: i64 = 7 * 24 * 3600;

/// A ledger lockfile older than this is treated as abandoned by a crashed
/// holder and reaped. It must comfortably exceed the WHOLE critical section,
/// whose worst case is dominated by the inner tasks-file lock's own bounded
/// acquire budget (`store::TASKS_LOCK_MAX_ATTEMPTS` × `TASKS_LOCK_SLEEP` ≈ 8s)
/// — otherwise a legitimately slow holder is reaped mid-claim and a second
/// claimer barges into the critical section, which is the very double-dispatch
/// this module exists to prevent.
const LEDGER_LOCK_STALE_SECS: u64 = 30;
/// Bounded blocking acquire: attempts × sleep ≈ 12s. Deliberately BELOW
/// [`LEDGER_LOCK_STALE_SECS`] so a waiter queued behind a legitimately slow
/// holder gives up (→ `Undetermined`, i.e. refuse and let the caller retry)
/// rather than concluding the holder crashed and reaping it.
const LEDGER_LOCK_MAX_ATTEMPTS: u32 = 2400;
const LEDGER_LOCK_SLEEP: std::time::Duration = std::time::Duration::from_millis(5);

fn now_unix() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        // A pre-epoch clock makes every entry look infinitely OLD, which would
        // stop excluding anything (fail-open). 0 makes them look infinitely
        // NEW, i.e. everything already claimed stays excluded — the
        // restrictive side.
        Err(_) => 0,
    }
}

/// One recorded claim. Enough for a human to find the work: which task, when,
/// and which checkout took it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct ClaimRecord {
    /// Task id as it appears in the claiming checkout's store.
    pub(crate) id: String,
    /// `task::hashkey(title, project)` — the content identity condukt's
    /// cross-session claim registry keys on, so a reader can correlate the two
    /// even if ids diverge between checkouts.
    pub(crate) hashkey: String,
    pub(crate) title: String,
    pub(crate) project: String,
    pub(crate) claimed_at: i64,
    /// The cwd of the claiming process — i.e. WHICH CHECKOUT took it.
    pub(crate) checkout: String,
    /// The store file the claim was selected from (observability only; the
    /// claim itself is NOT written into it — backlog f09db5ce).
    pub(crate) store: String,
    /// The claiming process's pid. Observability only: `backlog` is a one-shot
    /// CLI, so this pid is dead by the time anyone reads the ledger (the same
    /// reason `lock::LockInfo::pid` is not used to judge staleness).
    pub(crate) pid: u32,
    /// The claiming Claude Code session (`CLAUDE_CODE_SESSION_ID` of the
    /// claiming process), if it had one. This is the HOLDER identity that
    /// `backlog driver heartbeat --session-id S` refreshes (backlog 486e83ca).
    /// `None` — an older binary's entry, or a claim made outside a session —
    /// means nobody can refresh the lease, so it ages by `claimed_at` alone,
    /// exactly as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) session_id: Option<String>,
    /// When the holder session last proved itself alive by heartbeating
    /// (backlog 486e83ca). Staleness is measured from the NEWER of this and
    /// `claimed_at` ([`last_alive`]). Absent (older binaries, never
    /// heartbeated) = `claimed_at` only. A present-but-malformed value fails
    /// the whole ledger parse, which every reader turns into a refusal — an
    /// unreadable liveness field is never read as "the holder is dead".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) heartbeat_at: Option<i64>,
}

/// The last moment the lease's holder was observed alive: the newer of the
/// claim itself and the holder's last lease heartbeat. Every staleness and
/// retention decision in this module is measured from here.
fn last_alive(e: &ClaimRecord) -> i64 {
    match e.heartbeat_at {
        Some(h) => e.claimed_at.max(h),
        None => e.claimed_at,
    }
}

/// Is the lease still excluding its task at `now`? A future `last_alive`
/// (clock skew) saturates to a non-positive age, i.e. live — the restrictive
/// side.
fn is_live(e: &ClaimRecord, now: i64) -> bool {
    now.saturating_sub(last_alive(e)) < CLAIM_STALE_SECS
}

/// The ledger file's contents.
///
/// `entries` has NO `#[serde(default)]` on purpose: a file that does not carry
/// the field is not a ledger, and reading it as "no claims" would be the empty
/// set standing in for an unread one.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Ledger {
    entries: Vec<ClaimRecord>,
}

/// The claims directory. `override_dir` is for tests; production always uses
/// the machine-global `~/.backlog/claims`, which is the whole point — a ledger
/// inside any checkout would diverge exactly like the store does.
fn claims_dir(override_dir: Option<&Path>) -> PathBuf {
    match override_dir {
        Some(d) => d.to_path_buf(),
        None => base_dir("backlog").join("claims"),
    }
}

/// The append-only `--out-of-order` record (`claim_order`), beside the ledger.
pub(crate) fn out_of_order_path(identity: &str) -> PathBuf {
    claims_dir(None).join(format!(
        "{}.out-of-order.jsonl",
        crate::lock::project_slug(identity)
    ))
}

fn ledger_path(dir: &Path, identity: &str) -> PathBuf {
    dir.join(format!("{}.json", crate::lock::project_slug(identity)))
}

fn ledger_lock_path(dir: &Path, identity: &str) -> PathBuf {
    dir.join(format!("{}.lock", crate::lock::project_slug(identity)))
}

/// RAII: releases the ledger lock on every exit path (Ok, Err, unwind).
struct LedgerLockGuard {
    path: PathBuf,
}

impl Drop for LedgerLockGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Is the lockfile obviously abandoned (mtime older than the stale window)?
///
/// Both failure branches answer `false` = "not stale" = do NOT reap: a
/// lockfile we cannot stat, or a clock that reads its mtime as in the future,
/// is not evidence that its holder died. Refusing to reap keeps a live
/// holder's critical section intact (the restrictive side); the caller's
/// bounded budget still ends in `Undetermined` rather than waiting forever.
fn lock_is_stale(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    match modified.elapsed() {
        Ok(age) => age.as_secs() >= LEDGER_LOCK_STALE_SECS,
        Err(_) => false,
    }
}

/// Acquire the project-scoped ledger lock, BLOCKING (bounded). `create_new`
/// (O_EXCL) is the atomic acquire: exactly one racer creates the file.
///
/// Failure to acquire is `Undetermined`, never "no claims": we did not get to
/// look at the ledger at all.
fn acquire_ledger_lock(path: &Path) -> Determination<LedgerLockGuard> {
    for _ in 0..LEDGER_LOCK_MAX_ATTEMPTS {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(_f) => {
                return Determination::known(LedgerLockGuard {
                    path: path.to_path_buf(),
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if lock_is_stale(path) {
                    let _ = std::fs::remove_file(path);
                    continue;
                }
                std::thread::sleep(LEDGER_LOCK_SLEEP);
                continue;
            }
            Err(e) => {
                return Determination::undetermined(format!(
                    "the project-wide claim ledger lock {} could not be created: {e}",
                    path.display()
                ))
            }
        }
    }
    Determination::undetermined(format!(
        "the project-wide claim ledger lock {} stayed held for the whole ~{}s acquire budget; \
         another checkout is claiming right now",
        path.display(),
        (u64::from(LEDGER_LOCK_MAX_ATTEMPTS) * LEDGER_LOCK_SLEEP.as_millis() as u64) / 1000
    ))
}

/// Read the ledger.
///
/// An ABSENT file is a real observation — no checkout of this project has ever
/// claimed anything, so the set of live claims is genuinely empty (the same
/// `Absent` ≠ `Unreadable` distinction `divergence::LegacyStore` draws). Every
/// other outcome (unreadable, unparseable, a directory where a file belongs)
/// is `Undetermined`.
fn read_ledger(path: &Path) -> Determination<Ledger> {
    match std::fs::read_to_string(path) {
        Ok(txt) => match serde_json::from_str::<Ledger>(&txt) {
            Ok(l) => Determination::known(l),
            Err(e) => Determination::undetermined(format!(
                "the project-wide claim ledger {} exists but could not be parsed ({e}); which \
                 tasks other checkouts already claimed is UNKNOWN, not known to be none",
                path.display()
            )),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::known(Ledger {
            entries: Vec::new(),
        }),
        Err(e) => Determination::undetermined(format!(
            "the project-wide claim ledger {} exists but could not be read ({e}); which tasks \
             other checkouts already claimed is UNKNOWN, not known to be none",
            path.display()
        )),
    }
}

/// Publish the ledger atomically (temp file + rename), so a concurrent reader
/// never observes a partially-written ledger and mistakes it for a corrupt one.
fn write_ledger(path: &Path, ledger: &Ledger) -> std::result::Result<(), String> {
    let json = serde_json::to_string_pretty(ledger)
        .map_err(|e| format!("serializing the claim ledger: {e}"))?;
    let tmp = path.with_extension(format!(
        "tmp.{}.{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::write(&tmp, json.as_bytes()).map_err(|e| format!("writing {}: {e}", tmp.display()))?;
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(format!("publishing {}: {e}", path.display()))
        }
    }
}

/// The ids holding a LIVE lease ([`is_live`]) in `identity`'s
/// project-wide ledger — the set plain `next` excludes. See
/// [`live_lease_times`] for the semantics; this is its key set.
#[cfg(test)]
pub(crate) fn live_leases(
    identity: &str,
    override_dir: Option<&Path>,
) -> Determination<HashSet<String>> {
    live_lease_times(identity, override_dir).map(|m| m.into_keys().collect())
}

/// Every id holding a LIVE lease ([`is_live`]: holder seen alive within
/// [`CLAIM_STALE_SECS`]) in `identity`'s
/// project-wide ledger, mapped to the `claimed_at` of its NEWEST live entry —
/// the input of the derived `claimed` view of `list` (which needs the claim
/// time to tell a claimant's own later `fail` apart from a re-claim of an
/// older failed row, see `store::derive_claimed`) and, via its keys, of plain
/// `next`'s exclusion.
///
/// A read without the ledger lock: writers publish by atomic rename
/// ([`write_ledger`]), so a reader sees either the old or the new ledger,
/// never a torn one. An absent ledger is a real observation (no leases); an
/// unreadable or unparseable one is `Undetermined` — the caller must refuse
/// rather than render leased tasks as unclaimed. Never creates the claims
/// directory.
pub(crate) fn live_lease_times(
    identity: &str,
    override_dir: Option<&Path>,
) -> Determination<HashMap<String, i64>> {
    let dir = claims_dir(override_dir);
    read_ledger(&ledger_path(&dir, identity)).map(|l| {
        let now = now_unix();
        let mut out: HashMap<String, i64> = HashMap::new();
        for e in l.entries.iter().filter(|e| is_live(e, now)) {
            let at = out.entry(e.id.clone()).or_insert(e.claimed_at);
            *at = (*at).max(e.claimed_at);
        }
        out
    })
}

/// Only LIVE claims exclude. See the module docs: ageing out
/// [`CLAIM_STALE_SECS`] after the holder was last seen alive is what keeps a
/// dead claimant from making a task permanently unclaimable in every checkout.
fn live_ids(ledger: &Ledger, now: i64) -> HashSet<String> {
    ledger
        .entries
        .iter()
        .filter(|e| is_live(e, now))
        .map(|e| e.id.clone())
        .collect()
}

/// Claim the next eligible task for `identity`'s project, excluding whatever
/// ANY checkout of that project has already claimed.
///
/// The whole critical section, in order (see the module docs on lock order):
/// acquire the project-scoped ledger lock → read the ledger → select a
/// candidate from THIS checkout's store that holds no live lease → record it
/// in the ledger → release (guards drop). The tracked store is NOT written
/// (backlog f09db5ce): the ledger entry is the claim.
///
/// A failed reservation refuses the claim: a claim that is not in the ledger
/// is exactly the invisible double-dispatch this exists to prevent.
///
/// `Err` is reserved for a genuine store IO failure (already a non-zero exit
/// via `main`); `Determination::Undetermined` is a deliberate REFUSAL to
/// claim. Both resolve to the restrictive side — no task, non-zero exit — but
/// they are kept apart so a refusal never reads as a crash, or vice versa.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn claim_next(
    store_path: &Path,
    tag_filter: Option<&str>,
    project_filter: Option<&str>,
    identity: &str,
    session_id: Option<&str>,
    override_dir: Option<&Path>,
) -> Result<Determination<Option<Task>>> {
    let (claimed, moved) = claim_inner(
        store_path,
        tag_filter,
        project_filter,
        identity,
        session_id,
        override_dir,
        &HashSet::new(),
        None,
        false,
    )?;
    debug_assert!(
        moved.is_none(),
        "an unpinned claim never reports a moved pick"
    );
    Ok(claimed)
}

/// The outcome of [`claim_pinned`] when the critical section ran to a pick.
#[derive(Debug)]
pub(crate) enum PinnedClaim {
    /// The pinned candidate was the locked pick and is now reserved.
    Claimed(Box<Task>),
    /// The locked pick was NOT the pinned candidate: `Some(id)` names the
    /// ticket the lock would have handed out instead, `None` means nothing was
    /// eligible under the lock. NOTHING was reserved: the caller re-checks
    /// (backlog 78cee053), so a claim never falls onto a ticket whose repro
    /// was not re-run.
    Moved(Option<String>),
}

/// [`claim_next`], but the claim is PINNED to `pinned` (backlog 78cee053):
/// the candidate `next --claim` re-ran the stored repro of OUTSIDE every
/// lock. The locked pick excludes `skip` (tickets whose repro went green this
/// run) on top of the live leases; when that pick is not `pinned`, nothing
/// is reserved and [`PinnedClaim::Moved`] is returned instead.
///
/// `Undetermined` keeps the meaning it has in [`claim_next`]: a refusal
/// (ledger lock / read / reservation, or the tasks-file lock).
///
/// Same-session re-claim (backlog ca370e24): only when `renew_own` (set for an
/// explicit `--id` claim, never for a queue pick) and `pinned` already has a live
/// lease and EVERY live entry for it carries a non-empty session id equal to
/// the caller's non-empty `session_id`, the claim is idempotent: the lease is
/// refreshed (`heartbeat_at`) and no second entry is written. LIMITS: only the
/// pinned (`--id`) path; a different, empty or absent session id, an entry
/// without a session id, a lease aged out, or an unreadable/corrupt ledger all
/// keep the normal refusal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn claim_pinned(
    store_path: &Path,
    tag_filter: Option<&str>,
    project_filter: Option<&str>,
    identity: &str,
    session_id: Option<&str>,
    override_dir: Option<&Path>,
    skip: &HashSet<String>,
    pinned: &str,
    renew_own: bool,
) -> Result<Determination<PinnedClaim>> {
    let (claimed, moved) = claim_inner(
        store_path,
        tag_filter,
        project_filter,
        identity,
        session_id,
        override_dir,
        skip,
        Some(pinned),
        renew_own,
    )?;
    // A mismatch is checked FIRST: the inner refused the reservation on
    // purpose, and the Undetermined it produced for that is not a lock or IO
    // failure, so it must not be surfaced as one.
    if let Some(picked) = moved {
        return Ok(Determination::known(PinnedClaim::Moved(Some(picked))));
    }
    Ok(match claimed {
        Determination::Known(Some(t)) => Determination::known(PinnedClaim::Claimed(Box::new(t))),
        Determination::Known(None) => Determination::known(PinnedClaim::Moved(None)),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    })
}

/// The shared critical section of [`claim_next`] and [`claim_pinned`].
/// The second element is `Some(picked)` ONLY when `pinned` is set and the
/// locked pick was a different ticket (`picked` is its id); the reservation
/// was then refused, so nothing was written to the ledger.
#[allow(clippy::too_many_arguments)]
fn claim_inner(
    store_path: &Path,
    tag_filter: Option<&str>,
    project_filter: Option<&str>,
    identity: &str,
    session_id: Option<&str>,
    override_dir: Option<&Path>,
    skip: &HashSet<String>,
    pinned: Option<&str>,
    renew_own: bool,
) -> Result<(Determination<Option<Task>>, Option<String>)> {
    let dir = claims_dir(override_dir);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Ok((
            Determination::undetermined(format!(
                "the project-wide claim ledger directory {} could not be created ({e}); a claim \
                 that cannot be recorded project-wide would be invisible to every other checkout",
                dir.display()
            )),
            None,
        ));
    }

    // 1. WIDE lock first: every checkout of this project serializes here.
    let _ledger_guard = match acquire_ledger_lock(&ledger_lock_path(&dir, identity)) {
        Determination::Known(g) => g,
        // Forwarded, not re-minted: the origin already recorded this give-up.
        blocked @ Determination::Undetermined(_) => return Ok((blocked.map(|_| None), None)),
    };

    let path = ledger_path(&dir, identity);
    let mut ledger = match read_ledger(&path) {
        Determination::Known(l) => l,
        blocked @ Determination::Undetermined(_) => return Ok((blocked.map(|_| None), None)),
    };

    let now = now_unix();
    let mut excluded = live_ids(&ledger, now);
    // Tickets whose repro went green this run are not candidates either
    // (backlog 78cee053): without this the locked pick would keep landing on
    // the skipped ticket and the pinned claim could never succeed.
    excluded.extend(skip.iter().cloned());
    // Same-session re-claim by id (backlog ca370e24): see `renewable_by`.
    let renewing: Option<&str> = match (pinned, session_id) {
        (Some(want), Some(sid)) if renew_own && renewable_by(&ledger, want, sid, now) => {
            excluded.remove(want);
            Some(want)
        }
        _ => None,
    };
    // Set when the locked pick is not the pinned candidate (see below).
    let mut moved: Option<String> = None;

    let checkout = match std::env::current_dir() {
        Ok(d) => d.to_string_lossy().into_owned(),
        // Observability field only — it names who claimed, it does not gate
        // anything — so a failure to read the cwd is recorded verbatim rather
        // than refusing the claim.
        Err(e) => format!("<cwd unavailable: {e}>"),
    };
    let store_display = store_path.display().to_string();

    let mut reserve = |t: &Task| -> std::result::Result<(), String> {
        // PIN (backlog 78cee053): only the candidate whose repro was re-run
        // may be reserved. Any other pick is refused BEFORE the ledger is
        // touched, and recorded in `moved` so the caller re-checks instead of
        // reading this refusal as a lock / IO failure.
        if let Some(want) = pinned {
            if t.id != want {
                moved = Some(t.id.clone());
                return Err(format!(
                    "the locked pick {} is not the re-checked candidate {want}",
                    t.id
                ));
            }
        }
        if renewing == Some(t.id.as_str()) {
            // Already leased by this very session: refresh, never a 2nd entry.
            for e in ledger
                .entries
                .iter_mut()
                .filter(|e| e.id == t.id && is_live(e, now))
            {
                e.heartbeat_at = Some(now);
            }
            return write_ledger(&path, &ledger);
        }
        ledger.entries.push(ClaimRecord {
            id: t.id.clone(),
            hashkey: hashkey(&t.title, &t.project),
            title: t.title.clone(),
            project: t.project.clone(),
            claimed_at: now,
            checkout: checkout.clone(),
            store: store_display.clone(),
            pid: std::process::id(),
            session_id: session_id.map(str::to_string),
            heartbeat_at: None,
        });
        ledger
            .entries
            .retain(|e| now.saturating_sub(last_alive(e)) < LEDGER_RETENTION_SECS);
        write_ledger(&path, &ledger)
    };

    // 2. NARROW lock inside: `next_claim_with` takes the tasks-file lock and
    //    fails closed (Undetermined) if it cannot hold it.
    let claimed = store::next_claim_with(
        store_path,
        tag_filter,
        project_filter,
        &excluded,
        &mut reserve,
    )?;
    Ok((claimed, moved))
}

/// Refresh the leases `session_id` holds in `identity`'s project-wide ledger:
/// stamp `heartbeat_at = now` on every entry recorded with that session id
/// that is STILL LIVE (backlog 486e83ca). Called by `backlog driver
/// heartbeat`, which `/flow` runs every loop cycle, so a live driver keeps
/// its claims past [`CLAIM_STALE_SECS`] while a crashed one stops refreshing
/// and ages out one window after its last heartbeat.
///
/// An already-expired lease is NOT revived: once it stopped excluding, another
/// session may have reclaimed the task, and extending the dead lease would not
/// undo that — it would only make two holders look live.
///
/// Returns the number of leases refreshed. An ABSENT ledger is `Known(0)` (no
/// checkout of this project ever claimed; the claims dir is not created).
/// Every other failure — lock not acquired, ledger unreadable / unparseable /
/// not writable — is `Undetermined`: the caller must report that the leases
/// were NOT refreshed, never "refreshed 0", because a lease that silently fails
/// to refresh lapses under a live holder (the double dispatch this closes).
pub(crate) fn refresh_leases(
    identity: &str,
    session_id: &str,
    override_dir: Option<&Path>,
) -> Determination<usize> {
    let dir = claims_dir(override_dir);
    let path = ledger_path(&dir, identity);
    match std::fs::symlink_metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Determination::known(0),
        Err(e) => {
            return Determination::undetermined(format!(
                "could not stat the project-wide claim ledger {} ({e}); this session's claim \
                 leases were NOT refreshed",
                path.display()
            ))
        }
        Ok(_) => {}
    }
    let _guard = match acquire_ledger_lock(&ledger_lock_path(&dir, identity)) {
        Determination::Known(g) => g,
        blocked @ Determination::Undetermined(_) => return blocked.map(|_| 0),
    };
    let mut ledger = match read_ledger(&path) {
        Determination::Known(l) => l,
        blocked @ Determination::Undetermined(_) => return blocked.map(|_| 0),
    };
    let now = now_unix();
    let mut refreshed = 0usize;
    for e in ledger.entries.iter_mut() {
        if e.session_id.as_deref() == Some(session_id) && is_live(e, now) {
            e.heartbeat_at = Some(now);
            refreshed += 1;
        }
    }
    if refreshed == 0 {
        return Determination::known(0);
    }
    match write_ledger(&path, &ledger) {
        Ok(()) => Determination::known(refreshed),
        Err(why) => Determination::undetermined(format!(
            "{why}; this session's claim leases were NOT refreshed"
        )),
    }
}

/// Why [`release_lease`] did not release anything. Every variant is a REFUSAL:
/// the ledger was left byte-identical and the caller must exit non-zero.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReleaseRefusal {
    /// No entry for the id is live (never claimed, or already aged out).
    NoLiveLease,
    /// The live lease is held by a different session (named).
    OtherSession(String),
    /// The live lease carries no session id: its holder cannot be determined.
    NoSessionId,
    /// The ledger could not be stat'ed / locked / read / parsed / written.
    Ledger(String),
}

/// Is `id` already leased by exactly `session_id` (backlog ca370e24)? True only
/// when at least one entry for `id` is live and EVERY live entry for `id`
/// carries a non-empty session id equal to the caller's non-empty one (the
/// comparison `release_lease` uses). An empty/absent session id on either side,
/// another session's entry, or no live entry is `false` (restrictive: the
/// normal refusal stays). An unreadable ledger never reaches here.
fn renewable_by(ledger: &Ledger, id: &str, session_id: &str, now: i64) -> bool {
    if session_id.trim().is_empty() {
        return false;
    }
    let mut any = false;
    for e in ledger
        .entries
        .iter()
        .filter(|e| e.id == id && is_live(e, now))
    {
        any = true;
        match e.session_id.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(s) if s == session_id => {}
            _ => return false,
        }
    }
    any
}

/// Unlocked, read-only probe: does `session_id` already hold the live lease on
/// `id`? Any failure (absent / unreadable ledger) is `false` (restrictive).
/// A hint only: the claim itself re-checks under the ledger lock.
pub(crate) fn session_holds(
    identity: &str,
    id: &str,
    session_id: &str,
    override_dir: Option<&Path>,
) -> bool {
    let dir = claims_dir(override_dir);
    match read_ledger(&ledger_path(&dir, identity)) {
        Determination::Known(l) => renewable_by(&l, id, session_id, now_unix()),
        Determination::Undetermined(_) => false,
    }
}

/// Release the LIVE lease on `id` held by `session_id` in `identity`'s
/// project-wide ledger (`backlog unclaim`). Only the holder session may
/// release; the tracked store is never touched, so the task is immediately
/// claimable again by any checkout. This is the ONLY path that releases a
/// lease (`done` / `fail` / `cancel` / `edit` do not — see
/// `tests/claim_lease_release.rs`).
///
/// Every live entry for `id` must be held by `session_id`; one held by another
/// session, or one with no session id (holder undeterminable), refuses the
/// whole release and leaves the ledger untouched (CLAUDE.md §3). Stale entries
/// for `id` are kept as history and are not considered.
pub(crate) fn release_lease(
    identity: &str,
    id: &str,
    session_id: &str,
    override_dir: Option<&Path>,
) -> std::result::Result<(), ReleaseRefusal> {
    let dir = claims_dir(override_dir);
    let path = ledger_path(&dir, identity);
    match std::fs::symlink_metadata(&path) {
        // No checkout of this project ever claimed: there is no lease at all.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(ReleaseRefusal::NoLiveLease)
        }
        Err(e) => {
            return Err(ReleaseRefusal::Ledger(format!(
                "could not stat the project-wide claim ledger {} ({e})",
                path.display()
            )))
        }
        Ok(_) => {}
    }
    let _guard = match acquire_ledger_lock(&ledger_lock_path(&dir, identity)) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => {
            return Err(ReleaseRefusal::Ledger(why.as_str().to_string()))
        }
    };
    let mut ledger = match read_ledger(&path) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => {
            return Err(ReleaseRefusal::Ledger(why.as_str().to_string()))
        }
    };
    let now = now_unix();
    let mut any_live = false;
    for e in ledger
        .entries
        .iter()
        .filter(|e| e.id == id && is_live(e, now))
    {
        any_live = true;
        match e.session_id.as_deref().filter(|s| !s.trim().is_empty()) {
            None => return Err(ReleaseRefusal::NoSessionId),
            Some(s) if s != session_id => return Err(ReleaseRefusal::OtherSession(s.to_string())),
            Some(_) => {}
        }
    }
    if !any_live {
        return Err(ReleaseRefusal::NoLiveLease);
    }
    ledger.entries.retain(|e| !(e.id == id && is_live(e, now)));
    write_ledger(&path, &ledger).map_err(ReleaseRefusal::Ledger)
}

/// Test-only: backdate every entry of `identity`'s ledger to `claimed_at`, so
/// a test can make its leases stale without sleeping for an hour.
#[cfg(test)]
pub(crate) fn backdate_all_for_test(identity: &str, override_dir: Option<&Path>, claimed_at: i64) {
    let path = ledger_path(&claims_dir(override_dir), identity);
    let mut ledger = match read_ledger(&path) {
        Determination::Known(l) => l,
        Determination::Undetermined(why) => panic!("test ledger unreadable: {why:?}"),
    };
    for e in ledger.entries.iter_mut() {
        e.claimed_at = claimed_at;
    }
    write_ledger(&path, &ledger).expect("test ledger writable");
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_core::verdict::Required;

    /// A directory no other test can land in. The nanosecond clock ALONE is
    /// not enough: two of these tests running on parallel `cargo test` threads
    /// read the same timestamp (observed — one test then added its task to the
    /// other's store and was rejected as a duplicate), so a process-global
    /// counter disambiguates.
    fn tmp() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "backlog-ledger-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQ.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// One pending task, with a title unique to `dir` so the content-hashkey
    /// duplicate guard (which also consults the machine-global cross-session
    /// claim registry) can never make one test's fixture collide with
    /// another's.
    fn store_with_one_task(dir: &Path) -> PathBuf {
        let p = dir.join("tasks.toml");
        let title = format!("A task {}", dir.display());
        crate::store::add(&p, &title, "/proj", vec![], "", 100).unwrap();
        p
    }

    /// An unreadable ledger must REFUSE, and the refusal must not be
    /// expressible as "no task" — `Known(None)` would be read by a driver as an
    /// empty queue.
    #[test]
    fn unparseable_ledger_refuses_the_claim() {
        let dir = tmp();
        let store_path = store_with_one_task(&dir);
        let claims = dir.join("claims");
        std::fs::create_dir_all(&claims).unwrap();
        std::fs::write(ledger_path(&claims, "/proj"), "{ not json").unwrap();

        let out = claim_next(&store_path, None, None, "/proj", None, Some(&claims)).unwrap();
        match out.require() {
            Required::Determined(t) => panic!("expected a refusal, got {t:?}"),
            Required::Blocked(why) => assert!(
                why.as_str().contains("ledger"),
                "the reason must name the ledger: {why}"
            ),
        }
        // ...and the local store must be untouched: nothing was claimed.
        assert!(crate::store::load(&store_path).unwrap()[0].is_pending());
    }

    /// ANTI-VACUITY for the test above: a readable (absent) ledger claims.
    #[test]
    fn readable_ledger_claims_and_records() {
        let dir = tmp();
        let store_path = store_with_one_task(&dir);
        let claims = dir.join("claims");

        let out = claim_next(&store_path, None, None, "/proj", None, Some(&claims)).unwrap();
        let task = match out.require() {
            Required::Determined(t) => t.expect("a pending task must be claimed"),
            Required::Blocked(v) => panic!("unexpected refusal: {v:?}"),
        };
        assert_eq!(task.status, "claimed");

        let ledger = match read_ledger(&ledger_path(&claims, "/proj")).require() {
            Required::Determined(l) => l,
            Required::Blocked(v) => panic!("ledger must be readable: {v:?}"),
        };
        assert_eq!(ledger.entries.len(), 1);
        assert_eq!(ledger.entries[0].id, task.id);
        assert!(!ledger.entries[0].hashkey.is_empty());
    }

    /// The cross-checkout core, in-process: a task already recorded in the
    /// ledger is NOT handed out again, even though it is still `pending` in
    /// THIS checkout's own store (which is exactly the diverged state).
    #[test]
    fn a_task_already_claimed_elsewhere_is_not_handed_out_from_a_second_store() {
        let dir = tmp();
        let store_a = dir.join("a");
        let store_b = dir.join("b");
        std::fs::create_dir_all(&store_a).unwrap();
        std::fs::create_dir_all(&store_b).unwrap();
        let a = store_with_one_task(&store_a);
        // Checkout B's store is a byte copy of A's: same id, still pending.
        let b = store_b.join("tasks.toml");
        std::fs::copy(&a, &b).unwrap();
        let claims = dir.join("claims");

        let first = match claim_next(&a, None, None, "/proj", None, Some(&claims))
            .unwrap()
            .require()
        {
            Required::Determined(t) => t.expect("first claim"),
            Required::Blocked(v) => panic!("unexpected refusal: {v:?}"),
        };

        let second = match claim_next(&b, None, None, "/proj", None, Some(&claims))
            .unwrap()
            .require()
        {
            Required::Determined(t) => t,
            Required::Blocked(v) => panic!("unexpected refusal: {v:?}"),
        };
        assert!(
            second.is_none(),
            "the second checkout was handed {second:?}, already claimed as {} elsewhere",
            first.id
        );
        // B's own store must be untouched (nothing was claimed there).
        assert!(crate::store::load(&b).unwrap()[0].is_pending());
    }

    /// A ledger entry older than the store's own reclaim window stops
    /// excluding, or a dead claimant would strand the task in EVERY checkout.
    #[test]
    fn a_stale_ledger_entry_stops_excluding() {
        let dir = tmp();
        let store_path = store_with_one_task(&dir);
        let claims = dir.join("claims");
        std::fs::create_dir_all(&claims).unwrap();
        let id = crate::store::load(&store_path).unwrap()[0].id.clone();
        let stale = Ledger {
            entries: vec![ClaimRecord {
                id: id.clone(),
                hashkey: "0".to_string(),
                title: "A task".to_string(),
                project: "/proj".to_string(),
                claimed_at: now_unix() - CLAIM_STALE_SECS - 1,
                checkout: "/elsewhere".to_string(),
                store: "/elsewhere/.backlog/tasks.toml".to_string(),
                pid: 1,
                session_id: None,
                heartbeat_at: None,
            }],
        };
        write_ledger(&ledger_path(&claims, "/proj"), &stale).unwrap();

        match claim_next(&store_path, None, None, "/proj", None, Some(&claims))
            .unwrap()
            .require()
        {
            Required::Determined(t) => {
                assert_eq!(t.expect("a stale claim must be reclaimable").id, id)
            }
            Required::Blocked(v) => panic!("unexpected refusal: {v:?}"),
        }
    }

    /// A held ledger lock must REFUSE (undetermined), never claim unprotected
    /// and never answer "no task".
    #[test]
    fn a_held_ledger_lock_refuses_rather_than_claiming_unprotected() {
        let dir = tmp();
        let store_path = store_with_one_task(&dir);
        let claims = dir.join("claims");
        std::fs::create_dir_all(&claims).unwrap();
        // Hold the lock, fresh mtime, so it is neither reapable nor free. The
        // acquire budget is bounded, so this returns rather than hanging.
        let held = ledger_lock_path(&claims, "/proj");
        std::fs::write(&held, "").unwrap();

        let out = claim_next(&store_path, None, None, "/proj", None, Some(&claims)).unwrap();
        match out.require() {
            Required::Determined(t) => panic!("expected a refusal, got {t:?}"),
            Required::Blocked(why) => assert!(
                why.as_str().contains("lock"),
                "the reason must name the lock: {why}"
            ),
        }
        assert!(crate::store::load(&store_path).unwrap()[0].is_pending());
    }
}
