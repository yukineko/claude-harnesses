/// Lease lifecycle management.
use crate::event::LifecycleEvent;
use crate::lock::{LeaseLock, LockError};
use crate::store;
use anyhow::Result;
use serde_json::json;

/// Determine the session ID: from `--session` arg, or env var, or fallback to `pid-<pid>`.
fn resolve_session_id(session: Option<&str>) -> String {
    if let Some(s) = session {
        return s.to_string();
    }
    if let Ok(s) = std::env::var("CLAUDE_CODE_SESSION_ID") {
        return s;
    }
    format!("pid-{}", std::process::id())
}

/// Determine the run ID: from env var, or fallback to a timestamp-based id.
fn resolve_run_id() -> String {
    if let Ok(r) = std::env::var("OVERWATCH_RUN_ID") {
        return r;
    }
    format!("run-{}", store::now())
}

/// Default Jaccard threshold above which two anchors are flagged as possible
/// near-duplicates (§4.6a). Overridable via `OVERWATCH_DUP_THRESHOLD`.
const POSSIBLE_DUPLICATE_THRESHOLD: f64 = 0.6;

/// Sleep for the millisecond count named by env var `var`, if set and parseable.
/// No-op otherwise. Used only to widen a load->mutate->save race window in
/// concurrency integration tests; never set in production.
fn artificial_delay(var: &str) {
    if let Some(ms) = std::env::var(var).ok().and_then(|s| s.parse::<u64>().ok()) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

/// Test-only race-window widener for `begin()`'s load->check->save section.
/// Real process-spawn overhead (fork/exec/dynamic-link) dwarfs that section's
/// natural duration, so two racing `begin()` processes essentially never
/// interleave inside it by chance — a concurrency regression test needs a
/// deterministic way to force the interleave. No-op unless
/// `OVERWATCH_TEST_BEGIN_DELAY_MS` is set (never set outside the
/// `lease_concurrency` integration test), so production behavior is
/// unchanged.
fn artificial_race_delay() {
    artificial_delay("OVERWATCH_TEST_BEGIN_DELAY_MS");
}

/// Test-only race-window widener for the mutators (`run`/`end`/`heartbeat`/
/// `reap`), analogous to [`artificial_race_delay`] but keyed on a separate env
/// var so a test can stagger a mutator's save relative to a racing `begin()`.
/// No-op unless `OVERWATCH_TEST_MUTATOR_DELAY_MS` is set, so production behavior
/// is unchanged.
fn artificial_mutator_delay() {
    artificial_delay("OVERWATCH_TEST_MUTATOR_DELAY_MS");
}

/// Resolve the near-duplicate threshold: env override if a valid `[0,1]` float,
/// else the default.
fn duplicate_threshold() -> f64 {
    std::env::var("OVERWATCH_DUP_THRESHOLD")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| (0.0..=1.0).contains(v))
        .unwrap_or(POSSIBLE_DUPLICATE_THRESHOLD)
}

/// The text an anchor is fuzzy-matched on: its title plus done_criteria.
fn anchor_text(title: &str, done_criteria: Option<&str>) -> String {
    match done_criteria {
        Some(dc) => format!("{title} {dc}"),
        None => title.to_string(),
    }
}

/// Literal path prefix of a glob: the part before the first glob metacharacter,
/// with any trailing `/` removed (e.g. `crates/overwatch/src/**` -> `crates/overwatch/src`).
fn glob_prefix(g: &str) -> &str {
    let end = g.find(['*', '?', '[']).unwrap_or(g.len());
    g[..end].trim_end_matches('/')
}

/// Split a `--scope` CSV on top-level commas only: commas inside `{...}` brace
/// globs (`crates/{a,b}`) stay part of the entry. Entries are trimmed; empty
/// ones dropped.
pub fn split_scope_csv(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut cur = String::new();
    for c in s.chars() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    out.push(cur);
    out.into_iter()
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .collect()
}

/// Upper bound on brace-expansion alternatives; beyond it the scope is treated
/// as not normalizable (undeterminable -> restrictive).
const MAX_BRACE_ALTERNATIVES: usize = 64;

/// Expand `{a,b}` brace globs (nested allowed) into alternatives.
fn expand_braces(s: &str) -> Result<Vec<String>, String> {
    let Some(open) = s.find(['{', '}']) else {
        return Ok(vec![s.to_string()]);
    };
    if s.as_bytes()[open] == b'}' {
        return Err(format!("unbalanced '}}' in {s:?}"));
    }
    let mut depth = 0usize;
    let mut close = None;
    let mut commas = Vec::new();
    for (i, c) in s.char_indices().skip_while(|(i, _)| *i < open) {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            ',' if depth == 1 => commas.push(i),
            _ => {}
        }
    }
    let close = close.ok_or_else(|| format!("unbalanced '{{' in {s:?}"))?;
    let (pre, post) = (&s[..open], &s[close + 1..]);
    let mut bounds = vec![open];
    bounds.extend(commas);
    bounds.push(close);
    let mut out = Vec::new();
    for w in bounds.windows(2) {
        let alt = &s[w[0] + 1..w[1]];
        out.extend(expand_braces(&format!("{pre}{alt}{post}"))?);
        if out.len() > MAX_BRACE_ALTERNATIVES {
            return Err(format!("too many brace alternatives in {s:?}"));
        }
    }
    Ok(out)
}

fn has_glob_meta(seg: &str) -> bool {
    seg.contains(['*', '?', '['])
}

/// Lexically normalize one declared scope entry against the repo root:
/// brace-expand, make absolute paths inside `roots` repo-relative, strip `./`,
/// collapse `.`/`..`. Err (with the reason) when it escapes the repo or cannot
/// be normalized with certainty.
fn normalize_scope(raw: &str, roots: &[std::path::PathBuf]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for alt in expand_braces(raw.trim())? {
        let mut rel = alt.as_str();
        let stripped;
        if alt.starts_with('/') {
            let p = std::path::Path::new(&alt);
            let Some(r) = roots.iter().find_map(|root| p.strip_prefix(root).ok()) else {
                return Err(format!("absolute path {alt:?} is outside the repo"));
            };
            stripped = r.to_string_lossy().into_owned();
            rel = &stripped;
        }
        let mut segs: Vec<&str> = Vec::new();
        for seg in rel.split('/') {
            match seg {
                "" | "." => {}
                ".." => match segs.pop() {
                    None => return Err(format!("{alt:?} escapes the repo root")),
                    Some(p) if has_glob_meta(p) => {
                        return Err(format!("{alt:?} has '..' after a glob segment"))
                    }
                    Some(_) => {}
                },
                s => segs.push(s),
            }
        }
        out.push(if segs.is_empty() {
            "**".to_string() // the repo root itself covers everything
        } else {
            segs.join("/")
        });
    }
    out.dedup();
    Ok(out)
}

/// Normalize a whole declared scope list; the first failure aborts.
fn normalize_scopes(scope: &[String], cwd: &std::path::Path) -> Result<Vec<String>, String> {
    let root = harness_core::projkey::repo_root(cwd);
    let mut roots = vec![root.clone()];
    if let Ok(c) = root.canonicalize() {
        if c != root {
            roots.push(c);
        }
    }
    let mut out = Vec::new();
    for s in scope {
        out.extend(normalize_scope(s, &roots)?);
    }
    Ok(out)
}

/// Normalize a PEER's stored scope. Absolute entries recorded before
/// normalization existed (< 0.2.140) can point into a SIBLING worktree of the
/// same repo; those are made repo-relative against that worktree's own root,
/// but only when its main-worktree root (git common dir) provably equals this
/// checkout's. Anything unresolvable is Err (-> undetermined, never disjoint).
fn normalize_peer_scopes(scope: &[String], cwd: &std::path::Path) -> Result<Vec<String>, String> {
    use harness_core::verdict::Determination;
    let mut out = Vec::new();
    for s in scope {
        let own = normalize_scopes(std::slice::from_ref(s), cwd);
        let mut abs_err = match own {
            Ok(v) => {
                out.extend(v);
                continue;
            }
            Err(e) => e,
        };
        let first = expand_braces(s.trim())
            .ok()
            .and_then(|v| v.into_iter().next())
            .filter(|a| a.starts_with('/'));
        let Some(first) = first else {
            return Err(abs_err);
        };
        let mut anc = std::path::PathBuf::from(&first);
        while !anc.is_dir() {
            if !anc.pop() {
                return Err(abs_err);
            }
        }
        let peer_root = harness_core::projkey::repo_root(&anc);
        match (
            harness_core::projkey::main_worktree_root(&peer_root),
            harness_core::projkey::main_worktree_root(cwd),
        ) {
            (Determination::Known(a), Determination::Known(b)) if a == b => {}
            _ => {
                abs_err.push_str("; sibling worktree not provably in this repo");
                return Err(abs_err);
            }
        }
        let mut roots = vec![peer_root.clone()];
        if let Ok(c) = peer_root.canonicalize() {
            roots.push(c);
        }
        out.extend(normalize_scope(s, &roots)?);
    }
    Ok(out)
}

/// Path-boundary-aware relation: true when `a` and `b` are the same path, or one
/// is an ancestor directory of the other. Avoids false matches like `src/foo`
/// vs `src/foobar` (checks that the boundary is a `/`).
fn path_related(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    if short.is_empty() {
        return true; // a bare glob (e.g. `**`) covers everything
    }
    long.starts_with(short) && long.as_bytes().get(short.len()) == Some(&b'/')
}

/// Coarse overlap of two glob scopes via their literal prefixes. Deliberately
/// approximate: overwatch only raises an *early* warning (§4.5); condukt's
/// conflict-check makes the precise call.
fn scopes_overlap(a: &[String], b: &[String]) -> harness_core::verdict::Determination<bool> {
    if a.is_empty() || b.is_empty() {
        // If either scope is undeclared (empty), we cannot determine overlap.
        harness_core::verdict::Determination::undetermined("scope not declared")
    } else {
        // Both scopes are declared; check if they overlap.
        let overlaps = a.iter().any(|ga| {
            b.iter()
                .any(|gb| path_related(glob_prefix(ga), glob_prefix(gb)))
        });
        harness_core::verdict::Determination::known(overlaps)
    }
}

/// Terminal statuses `overwatch end --status` accepts (the vocabulary the flow
/// skill documents: `done` for a successful close, `abandoned` for a release
/// without completion). Anything else is rejected before the lease is touched.
const END_STATUSES: [&str; 2] = ["done", "abandoned"];

/// Take the lease lock or fail with a typed, command-named error. Contention
/// and an undetermined root are reported as different facts; neither is `Ok`.
pub(crate) fn lock_or_bail(cwd: &std::path::Path, cmd: &str) -> Result<LeaseLock> {
    LeaseLock::acquire_strict(cwd).map_err(|e| match e {
        LockError::PathUndetermined(_) | LockError::Io(_) => {
            anyhow::anyhow!("overwatch {cmd}: {e}; nothing was done (undetermined)")
        }
        LockError::NotAcquired => {
            anyhow::anyhow!("overwatch {cmd}: {e}; nothing was done (skipped)")
        }
    })
}

/// Begin a new lease for a task. If a live lease from another session already holds the key,
/// print a skip JSON to stdout and exit with code 1.
///
/// `scope` (files/globs) and `done_criteria` are the PDO session-anchor fields
/// (DESIGN §4.1/§4.2); both are optional so pre-existing callers that omit them
/// keep working unchanged. An empty `scope` means "not yet fixed".
///
/// A declared scope that overlaps a live peer's declared scope is REFUSED
/// (exit 1, no lease) unless `allow_overlap` (`--allow-overlap`) is set; with the
/// override the summary carries `overlap_override: true`.
///
/// On success prints a JSON summary to stdout (exit 0). It carries
/// `scope_overlap` (§4.5): other live leases (different key) whose scope overlaps
/// this one (only non-empty here under `--allow-overlap`). `scope_undeclared` lists the peers
/// whose overlap could not be determined because either side declared no scope
/// (backlog 56eb3f9a: undeclared is not the same as "no overlap"), and
/// `scope_declared` is false when this lease itself declared no scope — in that
/// case every peer lands in `scope_undeclared`, never silently in neither list.
pub fn begin(
    key: &str,
    title: &str,
    session: Option<&str>,
    scope: Vec<String>,
    done_criteria: Option<String>,
    allow_overlap: bool,
) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let session_id = resolve_session_id(session);
    let run_id = resolve_run_id();
    let now = store::now();

    // Hold the lease-registry lock across the whole load->check->save cycle so
    // two sessions racing begin() for the same key can never both pass the
    // is_held_by_other check before either saves (TOCTOU double-claim).
    // FAIL CLOSED on contention: rather than proceed to an unlocked load, check
    // and save (which under a timed-out contention is exactly what lets two
    // writers both claim the key), signal a skip (exit 1) like the
    // held-by-other path. An unresolvable root or a lock I/O failure is
    // reported separately as undetermined (non-zero), never as contention.
    let lock = match LeaseLock::acquire_strict(&cwd) {
        Ok(l) => l,
        Err(LockError::NotAcquired) => {
            println!("{}", json!({ "skipped": true, "reason": "lock_contended" }));
            std::process::exit(1);
        }
        // The root could not be resolved (no lock was attempted), or the lock
        // dir is unusable (I/O failure, no peer holds anything): NOT
        // contention. Report the undetermined state and exit non-zero.
        Err(e @ (LockError::PathUndetermined(_) | LockError::Io(_))) => {
            anyhow::bail!("overwatch begin: {e}; no lease was claimed (undetermined)");
        }
    };

    // Normalize the declared scope (./, ., .., absolute-in-repo, brace globs)
    // so overlap is compared on one canonical spelling and the lease stores it.
    // A scope that escapes the repo or cannot be normalized with certainty is
    // undeterminable -> refuse (CLAUDE.md section 3), never compare raw text.
    let scope = match normalize_scopes(&scope, &cwd) {
        Ok(s) => s,
        Err(why) => anyhow::bail!(
            "overwatch begin: scope could not be normalized ({why}); no lease was claimed (undetermined)"
        ),
    };

    // Load and reap stale leases
    let mut leases = store::load_leases(&cwd)?;
    store::reap_stale_recorded(&cwd, &mut leases, now)?;
    artificial_race_delay();

    // Check if key is held by a live OTHER session
    if store::is_held_by_other(&leases, key, &session_id, now) {
        let holder = &leases[key];
        let skip_json = json!({
            "skipped": true,
            "holder": {
                "session_id": holder.session_id,
                "run_id": holder.run_id,
                "heartbeat_at": holder.heartbeat_at,
            }
        });
        println!("{skip_json}");
        // std::process::exit skips destructors: release the lock explicitly
        // first, or it would leak until the next stale-pid reap.
        drop(lock);
        std::process::exit(1);
    }

    // Early scope-overlap warning (§4.5): other live leases (different key) whose
    // scope overlaps this one. When this lease declares no scope every peer is
    // reported in `scope_undeclared` (Undetermined), not dropped. Undeclared
    // stays advisory; a Known(true) overlap is refused below.
    //
    // Distinguish between peers with undeclared scope vs. declared non-overlapping scope.
    // This tri-state (via Determination<bool>) allows clients to see the difference and
    // make informed decisions.
    let (mut scope_overlap, mut scope_undeclared) = (Vec::new(), Vec::new());
    let scope_declared = !scope.is_empty();
    {
        for l in leases.values().filter(|l| l.key != key) {
            // Peer scopes recorded before normalization existed: normalize
            // best-effort (sibling-worktree absolutes are resolved via the git
            // common dir); unresolvable -> Undetermined -> scope_undeclared.
            let overlap = match normalize_peer_scopes(&l.scope, &cwd) {
                Ok(peer_scope) => scopes_overlap(&scope, &peer_scope),
                Err(why) => harness_core::verdict::Determination::undetermined(format!(
                    "peer scope not normalizable: {why}"
                )),
            };
            match overlap {
                harness_core::verdict::Determination::Known(true) => {
                    // Scopes overlap
                    scope_overlap.push(json!({ "key": l.key, "title": l.title, "scope": l.scope }));
                }
                harness_core::verdict::Determination::Known(false) => {
                    // Scopes declared but don't overlap — not included in either list
                }
                harness_core::verdict::Determination::Undetermined(_) => {
                    // Peer scope undeclared
                    scope_undeclared.push(json!({ "key": l.key, "title": l.title }));
                }
            }
        }
    }

    // Declared-scope overlap with a live peer is a REFUSAL (exit 1, no lease
    // created) unless `--allow-overlap` is given. Only Known(true) overlaps
    // reach `scope_overlap`; an undeclared side stays advisory (Undetermined).
    // The registry lock is still held, so the check and the save are atomic.
    if !scope_overlap.is_empty() && !allow_overlap {
        let peers: Vec<String> = scope_overlap
            .iter()
            .filter_map(|p| p["key"].as_str().map(str::to_string))
            .collect();
        println!(
            "{}",
            json!({
                "skipped": true,
                "reason": "scope_overlap",
                "message": format!(
                    "declared scope overlaps live peer lease(s): {}; pick another item or pass --allow-overlap",
                    peers.join(", ")
                ),
                "scope_overlap": scope_overlap,
            })
        );
        eprintln!(
            "overwatch begin refused: scope overlaps live peer lease(s) {} (use --allow-overlap to override)",
            peers.join(", ")
        );
        drop(lock);
        std::process::exit(1);
    }

    // Near-duplicate warning (§4.6a): other live leases (different key) whose
    // title/done_criteria are lexically similar (Jaccard ≥ threshold) to this
    // one. Advisory only — never changes the exit code. Reuses the shared
    // harness-core tokenizer/Jaccard so semantics match lesson search.
    let threshold = duplicate_threshold();
    let this_text = anchor_text(title, done_criteria.as_deref());
    let possible_duplicate: Vec<serde_json::Value> = leases
        .values()
        .filter(|l| l.key != key)
        .filter_map(|l| {
            let sim = harness_core::lessons::text_similarity(
                &this_text,
                &anchor_text(&l.title, l.done_criteria.as_deref()),
            );
            (sim >= threshold).then(|| json!({ "key": l.key, "title": l.title, "similarity": sim }))
        })
        .collect();

    // If same session already holds it, this is idempotent: just refresh
    // Otherwise insert new lease
    let claimed_at = leases.get(key).map(|l| l.claimed_at).unwrap_or(now);

    leases.insert(
        key.to_string(),
        store::Lease {
            key: key.to_string(),
            title: title.to_string(),
            session_id: session_id.clone(),
            run_id: run_id.clone(),
            claimed_at,
            heartbeat_at: now,
            scope,
            done_criteria,
        },
    );

    // Append Started event
    let event =
        LifecycleEvent::started(key.to_string(), title.to_string(), session_id, run_id, now);
    store::append_event(&cwd, &event)?;

    // Save updated leases
    store::save_leases(&cwd, &leases)?;

    // Advisory success summary (exit 0). `scope_overlap` is the §4.5 early
    // warning; `scope_undeclared` lists peers whose scope is undeclared;
    // `possible_duplicate` is the §4.6a near-duplicate warning. All three are
    // advisory and default to empty arrays.
    let overridden = allow_overlap && !scope_overlap.is_empty();
    let mut summary = json!({
        "scope_overlap": scope_overlap,
        "scope_undeclared": scope_undeclared,
        "scope_declared": scope_declared,
        "possible_duplicate": possible_duplicate,
    });
    // Present only when the override actually bypassed a refusal.
    if overridden {
        summary["overlap_override"] = json!(true);
    }
    println!("{summary}");

    Ok(())
}

/// Record that a task is running (heartbeat + event).
pub fn run(key: &str, note: Option<&str>) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let now = store::now();

    // Hold the lease-registry lock across the whole load->mutate->save cycle,
    // exactly as begin() does, so a concurrent mutator can never interleave on a
    // stale pre-begin snapshot and clobber a just-committed claim (TOCTOU).
    // FAIL CLOSED on contention or an unresolvable root: rather than proceed
    // to an unlocked load, mutate and save that could clobber a
    // concurrently-committed claim, record nothing and exit non-zero.
    let _lock = lock_or_bail(&cwd, "run")?;

    // Load leases
    let mut leases = store::load_leases(&cwd)?;
    store::reap_stale_recorded(&cwd, &mut leases, now)?;
    artificial_mutator_delay();

    // If the lease exists, update heartbeat. Otherwise just record the event (fail-soft).
    let (session_id, run_id, title) = if let Some(lease) = leases.get_mut(key) {
        lease.heartbeat_at = now;
        (
            lease.session_id.clone(),
            lease.run_id.clone(),
            lease.title.clone(),
        )
    } else {
        // Fail-soft: if no lease, still record the event with derived ids
        (resolve_session_id(None), resolve_run_id(), key.to_string())
    };

    // Append Running event
    let event = LifecycleEvent::running(
        key.to_string(),
        title,
        session_id,
        run_id,
        now,
        note.map(str::to_string),
    );
    store::append_event(&cwd, &event)?;

    // Save updated leases
    store::save_leases(&cwd, &leases)?;

    Ok(())
}

/// End a lease and release it.
///
/// `status` must be `done` or `abandoned`; any other value is rejected
/// (`Err`) before the lease is touched, leaving it held.
///
/// Three outcomes, never collapsed (backlog 3b056c02 / 6a9eb1ed): a held
/// lease is released -> `Ok` and `released lease <key>` on stdout; no lease
/// under `key` -> `Err` ("not released"), nothing is written; the lease lock
/// cannot be taken -> `Err` (undetermined, the lease is untouched). A write
/// that did nothing must not exit 0 — callers record a 0 as "released".
pub fn end(key: &str, status: &str) -> Result<()> {
    if !END_STATUSES.contains(&status) {
        anyhow::bail!(
            "overwatch end: unknown --status `{status}` (accepted: {}); lease `{key}` was NOT released",
            END_STATUSES.join("|")
        );
    }
    let cwd = std::env::current_dir()?;
    let now = store::now();

    // Hold the lease-registry lock across the whole load->mutate->save cycle,
    // exactly as begin() does, so a concurrent begin() can never have its fresh
    // claim clobbered by this end() saving a stale pre-begin snapshot (TOCTOU).
    // FAIL CLOSED on contention: skip rather than proceed to an unlocked
    // load, mutate and save, and REPORT the skip as a failure — the lease is
    // still held (it ages out via the stale reap), so this is not a release.
    let _lock = lock_or_bail(&cwd, "end").map_err(|e| {
        anyhow::anyhow!(
            "{e}; lease `{key}` was NOT released (it remains held until released or reaped)"
        )
    })?;

    // Load leases
    let mut leases = store::load_leases(&cwd)?;
    store::reap_stale_recorded(&cwd, &mut leases, now)?;
    artificial_mutator_delay();

    // Get lease info before removing it (for the event)
    let Some(lease) = leases.get(key) else {
        anyhow::bail!(
            "overwatch end: no lease held under key `{key}` (never begun, already ended, \
             or reaped as stale); nothing was released"
        );
    };
    let (session_id, run_id, title) = (
        lease.session_id.clone(),
        lease.run_id.clone(),
        lease.title.clone(),
    );

    // Append Ended event
    let event = LifecycleEvent::ended(
        key.to_string(),
        title,
        session_id,
        run_id,
        now,
        status.to_string(),
    );
    store::append_event(&cwd, &event)?;

    // Remove the lease
    leases.remove(key);

    // Save updated leases
    store::save_leases(&cwd, &leases)?;

    println!("released lease {key}");
    Ok(())
}

/// Refresh `key`'s heartbeat and, when its holder has a non-empty session id,
/// the heartbeat of every other lease held by that same session. Returns how
/// many leases were refreshed (0 when `key` is not held).
fn refresh_session_leases(leases: &mut store::LeaseRegistry, key: &str, now: i64) -> usize {
    let Some(session) = leases.get(key).map(|l| l.session_id.clone()) else {
        return 0;
    };
    let mut refreshed = 0;
    for (k, lease) in leases.iter_mut() {
        if k == key || (!session.is_empty() && lease.session_id == session) {
            lease.heartbeat_at = now;
            refreshed += 1;
        }
    }
    refreshed
}

/// Refresh the heartbeat for a held lease, and for every other lease held by
/// the same session (see [`refresh_session_leases`]). Prints
/// `{"refreshed": N}` — the number of leases refreshed, 0 when `key` is not
/// held.
pub fn heartbeat(key: &str) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let now = store::now();

    // Hold the lease-registry lock across the whole load->mutate->save cycle,
    // exactly as begin() does, so a concurrent mutator cannot interleave on a
    // stale snapshot and clobber a just-committed claim (TOCTOU). FAIL CLOSED on
    // contention or an unresolvable root: exit non-zero rather than proceed
    // unlocked or print `refreshed: 0` as if the call had run. The caller
    // (e.g. stuckguard's piggyback) decides whether a missed heartbeat matters.
    let _lock = lock_or_bail(&cwd, "heartbeat")?;

    // Load leases
    let mut leases = store::load_leases(&cwd)?;
    store::reap_stale_recorded(&cwd, &mut leases, now)?;
    artificial_mutator_delay();

    // A heartbeat on `key` is evidence that the session holding it is alive,
    // so every other live lease of that same session is refreshed too
    // (backlog a87134cd): stuckguard's per-tool-call piggyback heartbeats
    // only the ONE lease `lease --session` returns, and a live session's
    // other leases used to age past the TTL and be reaped, letting another
    // session claim work that was still in progress. An empty session id
    // identifies no session, so only `key` itself is refreshed then.
    let refreshed = refresh_session_leases(&mut leases, key, now);
    println!("{{\"refreshed\": {refreshed}}}");

    // Save updated leases
    store::save_leases(&cwd, &leases)?;

    Ok(())
}

/// Look up the live lease held by `session_id` (PDO anchor read path, §4.3/§5.1).
/// Stale leases are reaped first so only a live anchor is returned. If the
/// session holds more than one lease, the most recently claimed one is returned
/// (the session's current focus). Prints the lease as JSON when `json` is true,
/// else a short human line; prints nothing and exits 1 when there is no live
/// lease (fail-soft: callers treat a non-zero exit / empty output as "no anchor").
pub fn lease_for_session(session_id: &str, json: bool) -> Result<()> {
    let cwd = std::env::current_dir()?;
    let now = store::now();
    let mut leases = store::load_leases(&cwd)?;
    store::reap_stale(&mut leases, now);

    match pick_session_lease(&leases, session_id) {
        Some(lease) => {
            if json {
                println!("{}", serde_json::to_string(lease)?);
            } else {
                println!("{} — {}", lease.key, lease.title);
            }
            Ok(())
        }
        None => {
            // No live anchor for this session: silent, non-zero exit (fail-soft).
            std::process::exit(1);
        }
    }
}

/// Pure selection of a session's current anchor from a registry: the
/// most-recently-claimed lease held by `session_id` (its current focus), or
/// `None` if the session holds no lease. Separated from I/O so it is unit
/// testable.
fn pick_session_lease<'a>(
    leases: &'a store::LeaseRegistry,
    session_id: &str,
) -> Option<&'a store::Lease> {
    leases
        .values()
        .filter(|l| l.session_id == session_id)
        .max_by_key(|l| l.claimed_at)
}

/// Reap expired leases.
pub fn reap() -> Result<()> {
    let cwd = std::env::current_dir()?;
    let now = store::now();

    // Hold the lease-registry lock across the whole load->mutate->save cycle,
    // exactly as begin() does, so a concurrent begin() can never have its fresh
    // claim clobbered by this reap() saving a stale pre-begin snapshot (TOCTOU).
    // FAIL CLOSED on contention or an unresolvable root: exit non-zero rather
    // than proceed unlocked or print `reaped: 0` as if a pass had run.
    let _lock = lock_or_bail(&cwd, "reap")?;

    // Load and reap
    let mut leases = store::load_leases(&cwd)?;
    let before = leases.len();
    store::reap_stale_recorded(&cwd, &mut leases, now)?;
    artificial_mutator_delay();
    let after = leases.len();
    let reaped = before - after;

    // Save
    store::save_leases(&cwd, &leases)?;

    println!("{{\"reaped\": {}}}", reaped);

    Ok(())
}

#[cfg(test)]
#[cfg_attr(test, allow(clippy::panic, clippy::expect_used))]
mod tests {
    use super::*;

    #[test]
    fn resolve_session_id_uses_arg() {
        let id = resolve_session_id(Some("my-session"));
        assert_eq!(id, "my-session");
    }

    #[test]
    fn resolve_session_id_falls_back_to_pid() {
        // Clear the env var to test fallback
        std::env::remove_var("CLAUDE_CODE_SESSION_ID");
        let id = resolve_session_id(None);
        assert!(id.starts_with("pid-"));
    }

    #[test]
    fn resolve_run_id_generates_default() {
        let id = resolve_run_id();
        assert!(id.starts_with("run-"));
    }

    fn lease_at(key: &str, session: &str, claimed_at: i64) -> store::Lease {
        store::Lease {
            key: key.to_string(),
            title: format!("title-{key}"),
            session_id: session.to_string(),
            run_id: "r".to_string(),
            claimed_at,
            heartbeat_at: claimed_at,
            scope: Vec::new(),
            done_criteria: None,
        }
    }

    #[test]
    fn pick_session_lease_returns_most_recent_for_session() {
        let mut leases = store::LeaseRegistry::new();
        leases.insert("k1".into(), lease_at("k1", "sess-a", 100));
        leases.insert("k2".into(), lease_at("k2", "sess-a", 300)); // newer
        leases.insert("k3".into(), lease_at("k3", "sess-b", 999));

        let got = pick_session_lease(&leases, "sess-a").expect("sess-a has a lease");
        assert_eq!(got.key, "k2"); // most-recently-claimed of sess-a
    }

    #[test]
    fn pick_session_lease_none_when_session_absent() {
        let mut leases = store::LeaseRegistry::new();
        leases.insert("k1".into(), lease_at("k1", "sess-a", 100));
        assert!(pick_session_lease(&leases, "sess-x").is_none());
    }

    #[test]
    fn anchor_text_combines_title_and_done_criteria() {
        assert_eq!(anchor_text("do X", Some("tests green")), "do X tests green");
        assert_eq!(anchor_text("do X", None), "do X");
    }

    #[test]
    fn duplicate_threshold_defaults_without_env() {
        std::env::remove_var("OVERWATCH_DUP_THRESHOLD");
        assert_eq!(duplicate_threshold(), POSSIBLE_DUPLICATE_THRESHOLD);
    }

    #[test]
    fn glob_prefix_strips_metachars_and_trailing_slash() {
        assert_eq!(
            glob_prefix("crates/overwatch/src/**"),
            "crates/overwatch/src"
        );
        assert_eq!(glob_prefix("crates/foo/bar.rs"), "crates/foo/bar.rs");
        assert_eq!(glob_prefix("**"), "");
        assert_eq!(glob_prefix("src/*.rs"), "src");
    }

    #[test]
    fn scopes_overlap_matches_ancestor_and_exact_not_sibling() {
        use harness_core::verdict::Determination;

        // glob dir vs a file inside it -> Known(true)
        assert!(matches!(
            scopes_overlap(
                &["crates/overwatch/src/**".into()],
                &["crates/overwatch/src/store.rs".into()],
            ),
            Determination::Known(true)
        ));

        // exact same path -> Known(true)
        assert!(matches!(
            scopes_overlap(&["a/b.rs".into()], &["a/b.rs".into()]),
            Determination::Known(true)
        ));

        // sibling dirs sharing a string prefix but not a path boundary -> Known(false)
        assert!(matches!(
            scopes_overlap(
                &["crates/overwatch/**".into()],
                &["crates/overwatchX/**".into()],
            ),
            Determination::Known(false)
        ));

        // disjoint crates -> Known(false)
        assert!(matches!(
            scopes_overlap(
                &["crates/overwatch/**".into()],
                &["crates/stuckguard/**".into()],
            ),
            Determination::Known(false)
        ));
    }

    #[test]
    fn scopes_overlap_returns_tri_state() {
        use harness_core::verdict::Determination;

        // Both declared and overlapping -> Known(true)
        assert!(matches!(
            scopes_overlap(&["crates/a/**".into()], &["crates/a/b.rs".into()]),
            Determination::Known(true)
        ));

        // Both declared but disjoint -> Known(false)
        assert!(matches!(
            scopes_overlap(&["crates/a/**".into()], &["crates/b/**".into()]),
            Determination::Known(false)
        ));

        // First scope undeclared -> Undetermined
        assert!(matches!(
            scopes_overlap(&[], &["crates/a/b.rs".into()]),
            Determination::Undetermined(_)
        ));

        // Second scope undeclared -> Undetermined
        assert!(matches!(
            scopes_overlap(&["crates/a/b.rs".into()], &[]),
            Determination::Undetermined(_)
        ));

        // Both undeclared -> Undetermined
        assert!(matches!(
            scopes_overlap(&[], &[]),
            Determination::Undetermined(_)
        ));
    }
}
