//! Workspace trust: a shared gate for honoring *command strings* that come from
//! a project-local config file.
//!
//! Several plugins read a project-local config (`<root>/donegate.toml`,
//! `reviewgate.toml`, `beacon.toml`, `tdd.toml`, …) that "wins outright" over the
//! home config, and some of those configs carry shell command strings that the
//! plugin later runs (via `sh -c`) from a Stop / SessionStart hook. That means
//! merely opening (or cloning) a repository that ships such a file would run
//! attacker-controlled commands with the user's privileges.
//!
//! This module is the safe-by-default boundary: project-sourced commands are only
//! honored once the user has explicitly **trusted** that project root, mirroring
//! VS Code Workspace Trust / git's `safe.directory`.
//!
//! **What a plugin does with "untrusted" is the plugin's decision.** For a
//! *gate*, "a config was declared and I am refusing to honor it" is a refusal
//! to judge, so the gates block rather than rendering the refusal as "no
//! checks" (CLAUDE.md 3). A non-gate consumer (beacon's notifier command,
//! condukt's proof-dir superset) only drops or widens what it uses.
//!
//! [`is_trusted`] is exact canonical-path membership (or `HARNESS_TRUST_ALL`);
//! [`resolve`] is the same answer as the [`Trust`] enum. There is NO worktree
//! inheritance (user ruling 2026-11-08): a linked worktree is trusted only when
//! it is itself listed, which this repo's worktree creators do at creation.
//!
//! **Untrusted with a project config present is a refusal, not "defaults"**
//! for every gate consumer (donegate, reviewgate, propguard, tdd,
//! precommit-audit): falling back to built-in defaults / `Off` would silently
//! skip what the project declared (CLAUDE.md §3).
//!
//! The trust list lives in `~/.harness/trust.toml`:
//! ```toml
//! trusted = ["/abs/path/to/project", "/another/repo"]
//! ```
//! Paths are stored canonicalized (absolute) so a relative or `..`-laden cwd can
//! never spoof a trusted entry. The escape hatch `HARNESS_TRUST_ALL=1` trusts
//! every project (for CI / single-tenant machines that accept the risk).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{base_dir, env_bool};

/// On-disk form of the trust list.
#[derive(Debug, Default, Serialize, Deserialize)]
struct TrustFile {
    #[serde(default)]
    trusted: Vec<String>,
}

/// Path to the shared trust list (`~/.harness/trust.toml`).
pub fn trust_path() -> PathBuf {
    base_dir("harness").join("trust.toml")
}

/// Env escape hatch: `HARNESS_TRUST_ALL` set truthy trusts every project.
pub fn trust_all() -> bool {
    env_bool("HARNESS_TRUST_ALL").unwrap_or(false)
}

/// Normalize a project root to a canonical absolute key. Falls back to the path
/// as given when it can't be canonicalized (e.g. it doesn't exist yet), so the
/// stored key and a later lookup of the same path still agree.
fn normalize(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// Read the trust list for a **membership query** (is this root trusted?).
///
/// An unreadable or unparseable file yields an empty list here, and that is
/// only acceptable because every reader of it answers "not trusted" from an
/// empty list — the restricted side for a trust decision (a project config's
/// commands are then not honored). It must never feed a *write*: persisting
/// the empty default would wipe every existing grant. Writers use
/// [`read_file_strict`].
fn load_file() -> TrustFile {
    read_file_strict().unwrap_or_default()
}

/// Read the trust list for a **read-modify-write**. Absent file = empty list
/// (nothing trusted yet). Any other read error, or a file that does not parse,
/// is an `Err`: the caller must not write, because the only thing it could
/// write back is a list that has lost the entries it failed to read.
fn read_file_strict() -> std::io::Result<TrustFile> {
    let path = trust_path();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(TrustFile::default()),
        Err(e) => {
            return Err(std::io::Error::new(
                e.kind(),
                format!("cannot read trust list {}: {e}", path.display()),
            ))
        }
    };
    toml::from_str::<TrustFile>(&text).map_err(|e| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "trust list {} does not parse; refusing to rewrite it (fix or remove it by hand): {e}",
                path.display()
            ),
        )
    })
}

/// Every trusted project root, canonicalized.
pub fn list() -> Vec<PathBuf> {
    load_file().trusted.into_iter().map(PathBuf::from).collect()
}

/// Is this project root actually recorded in `~/.harness/trust.toml`?
///
/// Membership ONLY: unlike [`is_trusted`] this deliberately does **not** consult
/// the `HARNESS_TRUST_ALL` escape hatch, so it answers "did a human durably
/// trust this root?" rather than "may commands from this root be honored right
/// now?".
///
/// Use this — never [`is_trusted`] — when the answer decides whether to **write**
/// a durable trust entry. `HARNESS_TRUST_ALL` is a *transient*, per-process
/// hatch; gating a write on it lets a single run with the variable set mint a
/// **permanent** grant that outlives the variable (observed in
/// `condukt`'s worktree-trust propagation, backlog 5151605e F1: a worktree cut
/// from an untrusted repo stayed trusted after the variable was gone).
/// Propagating trust is not the same operation as granting it.
///
/// Reading (i.e. deciding whether to honor a project config in this process) is
/// the case the hatch exists for and should keep using [`is_trusted`].
pub fn is_listed(root: &Path) -> bool {
    let key = normalize(root);
    load_file().trusted.iter().any(|t| Path::new(t) == key)
}

/// Is this project root trusted to run commands sourced from its project-local
/// config? `HARNESS_TRUST_ALL` short-circuits to `true`; otherwise the root must
/// be present (canonicalized) in `~/.harness/trust.toml`. Default: `false`.
///
/// This is the predicate for *honoring* a project config in the current process.
/// For anything that persists a grant, use [`is_listed`].
pub fn is_trusted(root: &Path) -> bool {
    if trust_all() {
        return true;
    }
    is_listed(root)
}

/// How a project root's trust was resolved. Kept as an enum (rather than a
/// bool) so every collapse to a bool is explicit at the call site.
///
/// There is no worktree inheritance (user ruling 2026-11-08, #11 removed: a
/// gate must not look at any other worktree, and resolving a linked worktree's
/// trust from its main working tree's `.git/worktrees` metadata did exactly
/// that). A linked worktree is trusted only when it is itself listed; the
/// worktree creators in this repo (condukt `worktree::create`,
/// `scripts/session-worktree-init.py`, specforge `implement::run_task`)
/// register each worktree they cut from a listed repository at creation time.
///
/// [`Trust::Untrusted`] is the restricted side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trust {
    /// The root is listed in `~/.harness/trust.toml`, or `HARNESS_TRUST_ALL` is
    /// set truthy.
    Direct,
    /// Not trusted.
    Untrusted,
}

impl Trust {
    /// True only for [`Trust::Direct`]. Named (rather than `From<Trust> for
    /// bool`) so every collapse to a bool is explicit at the call site.
    #[must_use]
    pub fn is_trusted(&self) -> bool {
        !matches!(self, Trust::Untrusted)
    }
}

/// Resolve trust for a project root: [`Trust::Direct`] when [`is_trusted`]
/// (listed, or `HARNESS_TRUST_ALL`), else [`Trust::Untrusted`]. Reads only the
/// trust list — never the root's `.git` nor any other worktree's metadata (see
/// [`Trust`] for why worktree inheritance was removed).
#[must_use]
pub fn resolve(root: &Path) -> Trust {
    if is_trusted(root) {
        Trust::Direct
    } else {
        Trust::Untrusted
    }
}

/// Add a project root to the trust list (idempotent). Returns the canonical key
/// that was recorded.
///
/// Fails closed: an existing trust file that cannot be read or parsed is an
/// `Err` and the file is left untouched (rewriting it would drop every entry
/// that could not be read). The read-modify-write is serialized across
/// processes by an exclusive lock on a sibling lock file; failing to take that
/// lock is an `Err`, never an unserialized write (which would lose a
/// concurrent writer's entry). The new list is written atomically (tmp +
/// rename), so a concurrent reader never sees a truncated file; the fsyncs
/// happen after the lock is released but before `Ok` is returned.
pub fn add(root: &Path) -> std::io::Result<PathBuf> {
    add_with_lock_timeout(root, LOCK_TIMEOUT)
}

/// [`add`] with an explicit bound on waiting for the trust-list lock. `add`
/// delegates here with the default 10 s; the parameter exists so tests can
/// observe lock-wait behaviour under contention without waiting 10 s.
pub fn add_with_lock_timeout(
    root: &Path,
    lock_timeout: std::time::Duration,
) -> std::io::Result<PathBuf> {
    let key = normalize(root);
    let key_str = key.to_string_lossy().into_owned();

    let lock = TrustLock::acquire(lock_timeout)?;
    let mut file = read_file_strict()?;
    let mut written = None;
    if !file.trusted.iter().any(|t| t == &key_str) {
        file.trusted.push(key_str);
        written = Some(write_file(&file)?);
    }
    // The fsyncs run after the lock is released (see `write_file`). The
    // directory fsync also runs when the entry already existed: that entry
    // may have been renamed in by a writer whose fsyncs are still in flight,
    // and `Ok` must not promise durability the caller does not have.
    drop(lock);
    make_durable(written)?;
    Ok(key)
}

/// Remove a project root from the trust list (idempotent). Returns `true` if an
/// entry was actually removed. Same fail-closed read, lock and atomic write as
/// [`add`]: an unreadable / unparseable file is an `Err`, not "nothing to
/// remove".
pub fn remove(root: &Path) -> std::io::Result<bool> {
    let key = normalize(root);
    let lock = TrustLock::acquire(LOCK_TIMEOUT)?;
    let mut file = read_file_strict()?;
    let before = file.trusted.len();
    file.trusted.retain(|t| Path::new(t) != key);
    let removed = file.trusted.len() != before;
    let mut written = None;
    if removed {
        written = Some(write_file(&file)?);
    }
    // fsyncs after releasing the lock; same reasoning as in `add`.
    drop(lock);
    make_durable(written)?;
    Ok(removed)
}

/// Upper bound on waiting for the trust-list lock *without any holder
/// releasing it*. Holders only do one small read + write, so hitting this
/// means a stuck holder; the caller gets an `Err` rather than a write that
/// races it. The clock restarts each time a holder releases, so a long fair
/// queue of healthy holders is not mistaken for a stuck one.
const LOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const LOCK_BACKOFF: std::time::Duration = std::time::Duration::from_millis(5);

/// Exclusive advisory lock (`flock(2)`) on `trust.toml.lock`, held for the
/// whole read-modify-write. `flock` belongs to the open file description, so
/// it serializes threads of one process as well as separate processes, and it
/// is released by the kernel when the holder exits — no stale-lock stealing.
/// Threads of one process additionally queue fairly (see [`LOCK_QUEUE`]).
struct TrustLock {
    file: Option<std::fs::File>,
    ticket: u64,
}

/// In-process FIFO of waiters for the trust-list lock. `flock(LOCK_NB)`
/// polling has no queue, so under contention an unlucky waiter can lose every
/// race and time out even though no holder is stuck. Threads of this process
/// therefore line up here first; only the front waiter polls `flock` (which
/// then only contends with other processes), and the holder hands over by
/// releasing the `flock` before leaving the queue.
static LOCK_QUEUE: (std::sync::Mutex<LockQueue>, std::sync::Condvar) = (
    std::sync::Mutex::new(LockQueue {
        next: 0,
        waiting: std::collections::VecDeque::new(),
        released: 0,
    }),
    std::sync::Condvar::new(),
);

struct LockQueue {
    next: u64,
    waiting: std::collections::VecDeque<u64>,
    /// Number of holders that completed and released the lock (progress).
    released: u64,
}

fn queue_guard() -> std::sync::MutexGuard<'static, LockQueue> {
    // A poisoned queue only means a thread panicked while holding the mutex;
    // the queue data is still consistent (plain push/remove), so keep going.
    LOCK_QUEUE.0.lock().unwrap_or_else(|e| e.into_inner())
}

fn leave_queue(ticket: u64, released_lock: bool) {
    let mut q = queue_guard();
    if released_lock {
        q.released += 1;
    }
    q.waiting.retain(|t| *t != ticket);
    drop(q);
    LOCK_QUEUE.1.notify_all();
}

impl Drop for TrustLock {
    fn drop(&mut self) {
        // Release the flock first so the next in line gets it on its first try.
        drop(self.file.take());
        leave_queue(self.ticket, true);
    }
}

impl TrustLock {
    fn timed_out(lock_timeout: std::time::Duration, path: &std::path::Path) -> std::io::Error {
        std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            format!(
                "timed out after {lock_timeout:?} waiting for trust list lock {}",
                path.display()
            ),
        )
    }

    #[cfg(unix)]
    fn acquire(lock_timeout: std::time::Duration) -> std::io::Result<Self> {
        use std::os::unix::io::AsRawFd;
        let path = trust_path().with_extension("toml.lock");
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)?;
        // `start` is the last moment of observed progress. The timeout means
        // "no holder released the lock for `lock_timeout`" (a stuck holder),
        // not "my queue position took longer than `lock_timeout`": a fair
        // queue of N waiters legitimately takes N x hold-time, so the clock
        // restarts whenever any holder releases.
        let mut start = std::time::Instant::now();
        let (ticket, mut seen_releases) = {
            let mut q = queue_guard();
            let t = q.next;
            q.next += 1;
            q.waiting.push_back(t);
            (t, q.released)
        };
        // Wait for our turn at the front of the in-process queue.
        {
            let mut q = queue_guard();
            while q.waiting.front() != Some(&ticket) {
                if q.released != seen_releases {
                    seen_releases = q.released;
                    start = std::time::Instant::now();
                }
                let Some(left) = lock_timeout.checked_sub(start.elapsed()) else {
                    drop(q);
                    leave_queue(ticket, false);
                    return Err(Self::timed_out(lock_timeout, &path));
                };
                let (g, _) = LOCK_QUEUE
                    .1
                    .wait_timeout(q, left)
                    .unwrap_or_else(|e| e.into_inner());
                q = g;
            }
            // Our predecessor just left; polling flock starts a fresh window.
            start = std::time::Instant::now();
        }
        loop {
            // SAFETY: `file` owns a valid open descriptor for this call.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc == 0 {
                return Ok(TrustLock {
                    file: Some(file),
                    ticket,
                });
            }
            let err = std::io::Error::last_os_error();
            let contended = err.kind() == std::io::ErrorKind::WouldBlock
                || err.kind() == std::io::ErrorKind::Interrupted;
            if !contended {
                leave_queue(ticket, false);
                return Err(std::io::Error::new(
                    err.kind(),
                    format!("cannot lock trust list {}: {err}", path.display()),
                ));
            }
            if start.elapsed() >= lock_timeout {
                leave_queue(ticket, false);
                return Err(Self::timed_out(lock_timeout, &path));
            }
            std::thread::sleep(LOCK_BACKOFF);
        }
    }

    /// No cross-process lock is implemented off unix, so a write there cannot
    /// be serialized; refuse it rather than risk a lost update.
    #[cfg(not(unix))]
    fn acquire(_lock_timeout: std::time::Duration) -> std::io::Result<Self> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "trust list writes need a cross-process lock, which is only implemented on unix",
        ))
    }
}

/// Make a just-completed [`write_file`] durable: fsync the new file (if this
/// call wrote one) and then the directory holding the trust list. Callers run
/// this *after* releasing [`TrustLock`] and before reporting success. fsync is
/// the dominant cost of an add (measured: 100-220 ms per fsync on a loaded
/// disk, versus microseconds for the write and the rename), so holding the
/// lock across it made a healthy holder look stuck to every waiter.
fn make_durable(written: Option<std::fs::File>) -> std::io::Result<()> {
    if let Some(f) = written {
        f.sync_all()?;
    }
    let path = trust_path();
    let parent = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::File::open(&parent)?.sync_all()
}

/// Atomic replace: write a process-unique tmp file and rename it over the
/// trust list, so a concurrent reader never sees a truncated file. Returns the
/// open handle of the new file; the caller must run [`make_durable`] on it
/// after releasing the lock and before reporting success. Callers hold
/// [`TrustLock`].
///
/// Trade-off: the rename is visible before the data is fsynced, so a machine
/// crash inside that window (the fsync duration) can leave a truncated or
/// empty list -- earlier entries are lost, i.e. paths revert to untrusted.
/// `Ok` is still only returned after both fsyncs complete.
fn write_file(file: &TrustFile) -> std::io::Result<std::fs::File> {
    use std::io::Write;
    let path = trust_path();
    let parent = path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&parent)?;
    let body = toml::to_string(file).map_err(std::io::Error::other)?;
    let tmp = path.with_extension(format!("toml.tmp.{}", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(body.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        Ok(f)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests mutate the process-global HOME and HARNESS_TRUST_ALL, so they must
    // not run concurrently -- with each other OR with any other module's env
    // tests. Keeping the whole sequence in one #[test] only bought the first
    // half of that, and this comment used to claim the rest; config::tests
    // moves HOME too, and did it under a different lock. The guard below is
    // what actually holds. See crate::test_env for the measured failure.
    #[test]
    fn trust_roundtrip_and_env_override() {
        let _guard = crate::test_env::lock();
        let home = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", home.path());
        std::env::remove_var("HARNESS_TRUST_ALL");

        let root = proj.path();

        // Default: an unregistered project is untrusted.
        assert!(!is_trusted(root), "fresh project must be untrusted");
        assert!(list().is_empty());

        // After add(): trusted, and listed (canonicalized).
        let key = add(root).unwrap();
        assert!(is_trusted(root), "added project must be trusted");
        assert_eq!(list(), vec![key.clone()]);

        // add() is idempotent — no duplicate entries.
        add(root).unwrap();
        assert_eq!(list().len(), 1, "add must be idempotent");

        // The trust file actually exists on disk where we expect it.
        assert!(trust_path().exists());

        // remove() reverses it.
        assert!(remove(root).unwrap());
        assert!(!is_trusted(root), "removed project must be untrusted");
        assert!(!remove(root).unwrap(), "remove is idempotent");

        // HARNESS_TRUST_ALL trusts everything regardless of the list.
        std::env::set_var("HARNESS_TRUST_ALL", "1");
        assert!(is_trusted(root), "HARNESS_TRUST_ALL must override");
        std::env::set_var("HARNESS_TRUST_ALL", "0");
        assert!(!is_trusted(root), "HARNESS_TRUST_ALL=0 must not trust");
        std::env::remove_var("HARNESS_TRUST_ALL");
    }

    /// `is_listed` is the *membership* predicate: the transient env hatch must
    /// not be able to answer it. Callers that decide whether to WRITE a durable
    /// trust entry gate on this, so a `true` here from `HARNESS_TRUST_ALL`
    /// would turn a per-process hatch into a permanent grant (backlog 5151605e
    /// F1). Serialized by the same crate-wide env guard as the test above.
    #[test]
    fn is_listed_ignores_the_env_escape_hatch() {
        let _guard = crate::test_env::lock();
        let home = tempfile::tempdir().unwrap();
        let proj = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", home.path());
        std::env::remove_var("HARNESS_TRUST_ALL");

        let root = proj.path();
        assert!(!is_listed(root), "fresh project must not be listed");

        // The hatch flips `is_trusted` but must NOT flip membership.
        std::env::set_var("HARNESS_TRUST_ALL", "1");
        assert!(is_trusted(root), "apparatus: the hatch must be in effect");
        assert!(
            !is_listed(root),
            "HARNESS_TRUST_ALL made an unlisted root look listed: a transient hatch would then \
             authorize writing a permanent grant"
        );

        // And with the hatch still on, a genuinely listed root IS listed
        // (anti-vacuity: `is_listed` is not just a constant `false`).
        add(root).unwrap();
        assert!(is_listed(root), "an added root must be listed");
        std::env::remove_var("HARNESS_TRUST_ALL");
        assert!(is_listed(root), "…with or without the hatch");
        remove(root).unwrap();
        assert!(!is_listed(root), "a removed root must not be listed");
    }

    fn git(cwd: &Path, args: &[&str]) -> bool {
        crate::git_env::scrub(&mut std::process::Command::new("git"))
            .args(args)
            .current_dir(cwd)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    fn git_available() -> bool {
        crate::git_env::scrub(&mut std::process::Command::new("git"))
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }

    /// NO worktree inheritance (user ruling 2026-11-08): a linked worktree of a
    /// listed main working tree is Untrusted unless it is itself listed.
    /// Serialized against every other env-mutating test by
    /// `crate::test_env::lock()` (it mutates the process-global `HOME`).
    #[test]
    fn resolve_does_not_inherit_trust_from_the_main_worktree() {
        let _guard = crate::test_env::lock();
        if !git_available() {
            eprintln!("SKIPPED resolve_does_not_inherit_...: git unavailable");
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let base = tempfile::tempdir().unwrap();
        std::env::set_var("HOME", home.path());
        std::env::remove_var("HARNESS_TRUST_ALL");

        let main = base.path().join("main");
        std::fs::create_dir_all(&main).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.email", "t@t.com"][..],
            &["config", "user.name", "t"][..],
        ] {
            assert!(git(&main, args), "git {args:?}");
        }
        std::fs::write(main.join("f.txt"), "x\n").unwrap();
        assert!(git(&main, &["add", "-A"]));
        assert!(git(&main, &["commit", "-qm", "seed"]));

        let wt = base.path().join("wt");
        assert!(git(
            &main,
            &["worktree", "add", "-q", wt.to_str().unwrap(), "HEAD"]
        ));
        // Apparatus: this must really be a LINKED worktree, or the test proves
        // nothing about inheritance.
        assert!(wt.join(".git").is_file(), "apparatus: linked worktree");
        assert!(main.join(".git").is_dir(), "apparatus: main working tree");

        // 1. Nothing trusted => neither is trusted.
        assert_eq!(resolve(&main), Trust::Untrusted);
        assert_eq!(resolve(&wt), Trust::Untrusted);

        // 2. Trust the main working tree => the worktree is STILL Untrusted.
        add(&main).unwrap();
        assert_eq!(resolve(&main), Trust::Direct, "apparatus: main is trusted");
        assert_eq!(
            resolve(&wt),
            Trust::Untrusted,
            "a linked worktree of a trusted main tree must NOT inherit its trust"
        );
        assert!(!is_trusted(&wt));

        // 3. Untrusting the main tree changes nothing for the worktree.
        assert!(remove(&main).unwrap());
        assert_eq!(resolve(&wt), Trust::Untrusted);

        // 4. Trusting the WORKTREE directly works and reports Direct.
        add(&wt).unwrap();
        assert_eq!(resolve(&wt), Trust::Direct);
        assert!(remove(&wt).unwrap());

        // 5. A plain directory that is not a worktree at all is untrusted.
        let plain = base.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(resolve(&plain), Trust::Untrusted);

        // 6. A gitfile pointing at a trusted repo's tree is untrusted too.
        let bogus = base.path().join("bogus");
        std::fs::create_dir_all(&bogus).unwrap();
        std::fs::write(bogus.join(".git"), format!("gitdir: {}\n", main.display())).unwrap();
        add(&main).unwrap();
        assert_eq!(resolve(&bogus), Trust::Untrusted);
        assert!(remove(&main).unwrap());
    }
}
