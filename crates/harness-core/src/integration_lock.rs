//! The shared main-tree integration lock.
//!
//! Several Claude sessions in one repository integrate into the primary tree
//! (`condukt worktree merge`, `backlog add`'s row landing, ...). Each of those
//! makes a merge commit in the SAME working tree, so two of them at once race
//! on `index.lock` / `MERGE_HEAD`. This module is the one lock they all take,
//! so they queue instead of failing on each other's in-progress merge.
//!
//! - **File.** `<git common dir>/harness-main-integration.lock` ([`lock_path`]),
//!   i.e. the PRIMARY tree's `.git`, the same file from every linked worktree.
//! - **Protocol.** Exactly [`crate::run_lock`]'s: body is a
//!   [`crate::run_lock::LockInfo`] JSON, published atomically, a live pid is
//!   HELD (waited out), a provably dead pid is reaped.
//! - **Wait bound.** [`timeout_from_env`]: env `HARNESS_INTEGRATION_LOCK_TIMEOUT_MS`,
//!   default [`DEFAULT_TIMEOUT`], clamped to `[MIN_TIMEOUT, MAX_TIMEOUT]` so the
//!   wait can be neither zero (lock disabled) nor unbounded.
//! - **Cannot-determine is HELD.** An unresolvable git dir or any I/O failure
//!   is an `Err`; there is no way to get a guard that does not hold the lock.
//! - **Orphan merge.** [`acquire_for_merge`] additionally refuses when a
//!   `MERGE_HEAD` exists while we hold the lock: no live holder owns it, so it
//!   is a crashed integrator's, and it is left untouched.
//! - **Release.** Dropping the [`IntegrationGuard`] removes the file.

use crate::run_lock::{self, LockGuard};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// File name of the lock inside the git common dir.
pub const LOCK_NAME: &str = "harness-main-integration.lock";
/// Env var overriding the wait bound, in milliseconds.
pub const TIMEOUT_ENV: &str = "HARNESS_INTEGRATION_LOCK_TIMEOUT_MS";
/// Wait bound when the env var is unset or unparseable.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(120_000);
/// Smallest accepted wait bound (a `0` would disable the lock).
pub const MIN_TIMEOUT: Duration = Duration::from_millis(100);
/// Largest accepted wait bound (never wait unboundedly).
pub const MAX_TIMEOUT: Duration = Duration::from_millis(1_800_000);

/// Why the integration lock was not obtained. Every variant means NOT held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcquireError {
    /// A live (or not provably dead) holder kept the lock past the bound.
    Contended { path: PathBuf, timeout: Duration },
    /// The git dir could not be resolved or an I/O step failed.
    Io(String),
    /// The lock was free but a `MERGE_HEAD` is in progress (crashed integrator).
    MergeInProgress { merge_head: PathBuf },
}

impl std::fmt::Display for AcquireError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AcquireError::Contended { path, timeout } => write!(
                f,
                "integration lock {} is held by another session and was not released within {:?}; nothing was merged",
                path.display(),
                timeout
            ),
            AcquireError::Io(m) => write!(f, "integration lock could not be taken: {m}"),
            AcquireError::MergeInProgress { merge_head } => write!(
                f,
                "integration lock is free but a merge is in progress ({} exists); it was left untouched and nothing was merged: finish or abort that merge first",
                merge_head.display()
            ),
        }
    }
}

impl std::error::Error for AcquireError {}

/// RAII guard for a HELD integration lock; dropping releases it.
#[derive(Debug)]
pub struct IntegrationGuard {
    _inner: LockGuard,
    git_dir: PathBuf,
}

impl IntegrationGuard {
    /// The lock file path.
    pub fn path(&self) -> &Path {
        self._inner.path()
    }

    /// The git common dir the lock lives in.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }
}

fn common_dir(any_checkout: &Path) -> Result<PathBuf, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(any_checkout)
        .args(["rev-parse", "--git-common-dir"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .map_err(|e| format!("could not run git ({e})"))?;
    if !out.status.success() {
        return Err(format!(
            "`git rev-parse --git-common-dir` failed in {}: {}",
            any_checkout.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let raw = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if raw.is_empty() {
        return Err("empty git common dir".to_string());
    }
    let p = PathBuf::from(raw);
    let abs = if p.is_absolute() {
        p
    } else {
        any_checkout.join(p)
    };
    Ok(abs.canonicalize().unwrap_or(abs))
}

/// `<git common dir>/harness-main-integration.lock`. Infallible for display
/// purposes; if the git dir cannot be resolved it falls back to
/// `<any_checkout>/.git/...` — [`acquire`] does NOT use the fallback, it
/// refuses instead.
pub fn lock_path(any_checkout: &Path) -> PathBuf {
    match common_dir(any_checkout) {
        Ok(d) => d.join(LOCK_NAME),
        Err(_) => any_checkout.join(".git").join(LOCK_NAME),
    }
}

/// Parse a raw env value into the bounded wait. Unset/unparseable/zero →
/// default; otherwise clamped to `[MIN_TIMEOUT, MAX_TIMEOUT]`.
pub fn parse_timeout(raw: Option<&str>) -> Duration {
    match raw.and_then(|s| s.trim().parse::<u64>().ok()) {
        Some(ms) if ms > 0 => Duration::from_millis(ms).clamp(MIN_TIMEOUT, MAX_TIMEOUT),
        _ => DEFAULT_TIMEOUT,
    }
}

/// The wait bound from [`TIMEOUT_ENV`].
pub fn timeout_from_env() -> Duration {
    parse_timeout(std::env::var(TIMEOUT_ENV).ok().as_deref())
}

/// Take the integration lock, waiting at most `timeout` for a live holder.
/// `Err` = NOT held. The caller must perform the merge section only on `Ok`
/// and keep the guard alive until it is done.
pub fn acquire(any_checkout: &Path, timeout: Duration) -> Result<IntegrationGuard, AcquireError> {
    let git_dir = common_dir(any_checkout).map_err(AcquireError::Io)?;
    let path = git_dir.join(LOCK_NAME);
    match run_lock::acquire(path.clone(), timeout) {
        Ok(g) => Ok(IntegrationGuard { _inner: g, git_dir }),
        Err(run_lock::AcquireError::Contended { .. }) => {
            Err(AcquireError::Contended { path, timeout })
        }
        Err(run_lock::AcquireError::Io(m)) => Err(AcquireError::Io(m)),
    }
}

/// [`acquire`] with the env-configured bound, then refuse if a `MERGE_HEAD`
/// exists. Holding the lock means no live integrator owns that merge, so it is
/// a crashed one's and is left untouched (a live holder's merge was waited
/// out by [`acquire`] instead).
pub fn acquire_for_merge(any_checkout: &Path) -> Result<IntegrationGuard, AcquireError> {
    let guard = acquire(any_checkout, timeout_from_env())?;
    let merge_head = guard.git_dir().join("MERGE_HEAD");
    // `exists()` swallows I/O errors into false; use metadata so an
    // undeterminable state refuses rather than reading as "no merge".
    match std::fs::symlink_metadata(&merge_head) {
        Ok(_) => Err(AcquireError::MergeInProgress { merge_head }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(guard),
        Err(e) => Err(AcquireError::Io(format!(
            "cannot determine whether {} exists ({e})",
            merge_head.display()
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeout_default_and_clamp() {
        assert_eq!(parse_timeout(None), DEFAULT_TIMEOUT);
        assert_eq!(parse_timeout(Some("abc")), DEFAULT_TIMEOUT);
        assert_eq!(parse_timeout(Some("0")), DEFAULT_TIMEOUT);
        assert_eq!(parse_timeout(Some("1")), MIN_TIMEOUT);
        assert_eq!(parse_timeout(Some("1000")), Duration::from_millis(1000));
        assert_eq!(parse_timeout(Some("999999999999")), MAX_TIMEOUT);
    }

    fn tmp_repo(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("il-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let ok = Command::new("git")
            .args(["init", "-q"])
            .arg(&d)
            .status()
            .unwrap()
            .success();
        assert!(ok);
        d
    }

    #[test]
    fn acquire_release_and_contend() {
        let d = tmp_repo("a");
        let lp = lock_path(&d);
        assert!(lp.ends_with(LOCK_NAME));
        let g = acquire(&d, Duration::from_millis(200)).unwrap();
        assert!(lp.exists());
        let e = acquire(&d, Duration::from_millis(200)).unwrap_err();
        assert!(matches!(e, AcquireError::Contended { .. }));
        assert!(e.to_string().contains("integration lock"));
        drop(g);
        assert!(!lp.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn orphan_merge_head_refused_and_lock_released() {
        let d = tmp_repo("b");
        let mh = d.join(".git/MERGE_HEAD");
        std::fs::write(&mh, "deadbeef\n").unwrap();
        let e = acquire_for_merge(&d).unwrap_err();
        assert!(matches!(e, AcquireError::MergeInProgress { .. }));
        assert!(e.to_string().contains("integration lock is free"));
        assert!(mh.exists());
        assert!(!lock_path(&d).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn not_a_repo_is_refused() {
        let d = std::env::temp_dir().join(format!("il-norepo-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // Only meaningful when the temp dir is not inside a repo; either way it
        // must never yield a guard without a lock file.
        if let Ok(g) = acquire(&d, Duration::from_millis(100)) {
            assert!(g.path().exists());
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
