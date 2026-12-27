//! Low-level access to the fde state directory: per-target directories,
//! three-valued JSON reads and atomic JSON writes.
//!
//! Layout: `<state_dir>/<uid>/<repo-key>/targets/<state_key>/<file>.json` (legacy: `<state_dir>/targets/<state_key>/`). Nothing here ever
//! writes inside a target; callers pass the state directory resolved by
//! [`crate::target::state_dir`].
//!
//! Every IO or parse failure is `Undetermined`; a file that does not exist is
//! the determined answer `Known(None)` (absent), never conflated with an
//! unreadable one.
//!
//! # Locks (R2, fde-parallel)
//!
//! [`locked_update`] runs a read-modify-write under an exclusive advisory
//! lock (`File::try_lock`, flock) on a lock file next to the data. Two lock
//! files exist per target: `evidence.lock` (the evidence ledger, taken in
//! `evidence.rs`) and `classify-streak.lock` (the classify streak, taken in
//! `classify.rs`). Lock order is fixed: `evidence.lock` first, then
//! `classify-streak.lock` (the streak reset after a recorded success runs
//! inside the evidence lock); the classify code never takes `evidence.lock`,
//! so no cycle exists. A lock not taken within the bound is `Undetermined`,
//! never a silent unlocked write.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use harness_core::verdict::Determination;
use serde::de::DeserializeOwned;
use serde::Serialize;

pub mod scoped;

/// Directory holding all fde state for the target with `state_key`:
/// `<state>/<uid>/<repo-key>/targets/<key>` (see [`scoped`]), or the legacy
/// `<state>/targets/<key>` while the target is unmigrated.
pub fn target_dir(state_dir: &Path, state_key: &str) -> PathBuf {
    scoped::resolve_dir(state_dir, state_key)
}

/// Read and parse the JSON file `path`.
///
/// * `Known(None)` — the file does not exist (`NotFound`).
/// * `Known(Some(v))` — read and parsed.
/// * `Undetermined` — any other read error (permissions, IO) or a parse error.
#[track_caller]
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Determination<Option<T>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Determination::known(None),
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot read state file {}: {e}",
                path.display()
            ))
        }
    };
    match serde_json::from_slice::<T>(&bytes) {
        Ok(v) => Determination::known(Some(v)),
        Err(e) => Determination::undetermined(format!(
            "state file {} is corrupt (not the expected JSON): {e}",
            path.display()
        )),
    }
}

/// Atomically write `value` as JSON to `path`: the bytes go to a temp file in
/// the same directory, are fsynced, and the temp file is renamed over `path`.
/// The parent directory is created when missing. `Known(())` only when the
/// rename succeeded; every failure is `Undetermined` (and the temp file is
/// removed on a best-effort basis — its removal failing does not change the
/// answer, which is already `Undetermined`).
#[track_caller]
pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Determination<()> {
    let mut json = match serde_json::to_vec_pretty(value) {
        Ok(j) => j,
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot serialize state for {}: {e}",
                path.display()
            ))
        }
    };
    json.push(b'\n');
    write_bytes_atomic(path, &json)
}

/// Atomically write `bytes` verbatim to `path` (same temp file + fsync +
/// rename protocol and failure semantics as [`write_json_atomic`], without
/// any re-serialization: the file is byte-identical to `bytes`).
#[track_caller]
pub fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Determination<()> {
    let Some(dir) = path.parent() else {
        return Determination::undetermined(format!(
            "state file {} has no parent directory",
            path.display()
        ));
    };
    if let Err(e) = std::fs::create_dir_all(dir) {
        return Determination::undetermined(format!(
            "cannot create state directory {}: {e}",
            dir.display()
        ));
    }
    let Some(name) = path.file_name() else {
        return Determination::undetermined(format!(
            "state file {} has no file name",
            path.display()
        ));
    };
    // The temp file is created exclusively (O_CREAT|O_EXCL, plus O_NOFOLLOW on
    // unix) under a name that is not predictable from the pid alone, so a
    // symlink planted at a guessed name is never followed. A name that already
    // exists (planted or stale) is skipped; after a bounded number of attempts
    // the write fails closed (`Undetermined`) rather than falling back to
    // `File::create`.
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut tmp = std::path::PathBuf::new();
    let mut created = None;
    let mut last_err = None;
    for _ in 0..16 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        tmp = dir.join(atomic_tmp_name(name, std::process::id(), seq, nanos));
        let mut oo = std::fs::OpenOptions::new();
        oo.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            oo.custom_flags(libc::O_NOFOLLOW);
        }
        match oo.open(&tmp) {
            Ok(f) => {
                created = Some(f);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last_err = Some(e),
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
    }
    let Some(mut f) = created else {
        let why = last_err
            .map(|e| e.to_string())
            .unwrap_or_else(|| "no attempt made".to_string());
        return Determination::undetermined(format!(
            "cannot create temp file for state file {}: {why}",
            path.display()
        ));
    };

    let written = (|| -> std::io::Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    match written {
        Ok(()) => Determination::known(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Determination::undetermined(format!("cannot write state file {}: {e}", path.display()))
        }
    }
}

/// Bound on waiting for a state lock (a judgment, not a measurement: the
/// locked window is a file read and one atomic write, so a wait this long
/// means something is wrong and resolves to `Undetermined`).
pub const LOCK_BOUND: Duration = Duration::from_secs(30);

/// Run `f` while holding an exclusive advisory lock on `lock_path`.
///
/// The lock is `File::try_lock` polled until `bound` has elapsed; the OS
/// releases it at process end, so a killed process leaves no stale lock.
/// `Undetermined` when the lock file cannot be opened, the lock is not taken
/// within `bound`, or `try_lock` fails for another reason; `f` is not run in
/// that case. The lock is released when `f` returns.
#[track_caller]
pub fn locked_update<T>(
    lock_path: &Path,
    bound: Duration,
    f: impl FnOnce() -> Determination<T>,
) -> Determination<T> {
    if let Some(parent) = lock_path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            return Determination::undetermined(format!(
                "cannot create the directory of lock {}: {e}",
                lock_path.display()
            ));
        }
    }
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
    {
        Ok(f) => f,
        Err(e) => {
            return Determination::undetermined(format!(
                "cannot open lock {}: {e}",
                lock_path.display()
            ))
        }
    };
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Ok(()) => break,
            Err(std::fs::TryLockError::WouldBlock) => {
                if start.elapsed() >= bound {
                    return Determination::undetermined(format!(
                        "lock {} not taken within {}s (held by another fde process)",
                        lock_path.display(),
                        bound.as_secs_f64()
                    ));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(std::fs::TryLockError::Error(e)) => {
                return Determination::undetermined(format!(
                    "cannot lock {}: {e}",
                    lock_path.display()
                ))
            }
        }
    }
    let out = f();
    let _ = file.unlock();
    out
}

/// Remove `path`. `Known(())` when it was removed or did not exist; any
/// other failure is `Undetermined`.
#[track_caller]
pub fn remove_if_present(path: &Path) -> Determination<()> {
    match std::fs::remove_file(path) {
        Ok(()) => Determination::known(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Determination::known(()),
        Err(e) => {
            Determination::undetermined(format!("cannot remove state file {}: {e}", path.display()))
        }
    }
}

/// Name of the atomic writer's temp file: `.<name>.tmp.<pid>.<seq>.<nanos:08x>`.
/// The single source of the format; [`is_atomic_tmp_name`] parses exactly this.
fn atomic_tmp_name(name: &std::ffi::OsStr, pid: u32, seq: u64, nanos: u32) -> std::ffi::OsString {
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".tmp.{pid}.{seq}.{nanos:08x}"));
    tmp_name
}

/// True iff `name` is exactly an [`atomic_tmp_name`] product: leading `.`, a non-empty
/// base, then `.tmp.<pid decimal>.<seq decimal>.<nanos hex, >= 8 digits>` and nothing else.
/// A name merely containing `.tmp.` does not match. Used to tolerate the vanishing of a
/// concurrent writer's temp file during a directory scan (a temp file is never a target dir).
pub fn is_atomic_tmp_name(name: &std::ffi::OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    let mut it = name.rsplitn(4, '.');
    let (Some(nanos), Some(seq), Some(pid), Some(rest)) =
        (it.next(), it.next(), it.next(), it.next())
    else {
        return false;
    };
    let dec = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let Some(base) = rest.strip_suffix(".tmp") else {
        return false;
    };
    dec(pid)
        && dec(seq)
        && nanos.len() >= 8
        && nanos
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && base.len() > 1
        && base.starts_with('.')
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    #[test]
    fn atomic_tmp_matcher_exact_only() {
        use super::{atomic_tmp_name, is_atomic_tmp_name};
        use std::ffi::OsStr;
        let n = atomic_tmp_name(OsStr::new("registration.json"), 4242, 7, 5);
        assert!(is_atomic_tmp_name(&n), "{n:?}");
        assert!(is_atomic_tmp_name(OsStr::new(".x.tmp.1.2.0000abcd")));
        for bad in [
            "x.tmp.y",
            "foo.tmp.123",
            "x.tmp.1.2.00000000",
            ".x.tmp.1.2",
            ".x.tmp.a.2.00000000",
            ".x.tmp.1.b.00000000",
            ".x.tmp.1.2.0000000",
            ".x.tmp.1.2.0000000g",
            "..tmp.1.2.00000000",
            ".tmp.1.2.00000000",
            ".x.tmp.1.2.00000000.bak",
            ".x.tmp.1.2.00000000/",
            "",
        ] {
            assert!(!is_atomic_tmp_name(OsStr::new(bad)), "{bad}");
        }
    }

    // R2: the read-modify-write of a state file is serialized by
    // `locked_update(lock_path, bound, closure)`; the closure returns a
    // `Determination<T>` and the helper returns that same `Determination<T>`
    // (or `Undetermined` when the lock is not taken within `bound`).

    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Barrier};
    use std::time::{Duration, Instant};

    const THREADS: usize = 8;

    fn rmw_append(data: &Path, id: usize) -> Determination<()> {
        let mut list: Vec<usize> = match read_json::<Vec<usize>>(data) {
            Determination::Known(Some(l)) => l,
            Determination::Known(None) => Vec::new(),
            Determination::Undetermined(why) => {
                return Determination::undetermined(why.as_str().to_string())
            }
        };
        std::thread::sleep(Duration::from_millis(50));
        list.push(id);
        write_json_atomic(data, &list)
    }

    /// All 8 ids present exactly once; an unparsable or partial file is "no".
    fn all_ids_survive(data: &Path) -> bool {
        match read_json::<Vec<usize>>(data) {
            Determination::Known(Some(mut l)) => {
                l.sort_unstable();
                l == (0..THREADS).collect::<Vec<_>>()
            }
            _ => false,
        }
    }

    fn run_bare(data: &Path) {
        let barrier = Arc::new(Barrier::new(THREADS));
        let handles: Vec<_> = (0..THREADS)
            .map(|i| {
                let b = barrier.clone();
                let d = data.to_path_buf();
                std::thread::spawn(move || {
                    b.wait();
                    // The write result is deliberately not asserted: a lost
                    // update, an Undetermined write and a torn file all count
                    // as "not all 8 ids survive".
                    let _ = rmw_append(&d, i);
                })
            })
            .collect();
        for h in handles {
            let _ = h.join();
        }
    }

    #[test]
    fn locked_update_serializes_eight_overlapping_writers() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("list.json");
        let lock = dir.path().join("list.lock");
        assert!(matches!(
            write_json_atomic(&data, &Vec::<usize>::new()),
            Determination::Known(())
        ));

        let barrier = Arc::new(Barrier::new(THREADS));
        let handles: Vec<_> = (0..THREADS)
            .map(|i| {
                let b = barrier.clone();
                let d = data.clone();
                let l = lock.clone();
                std::thread::spawn(move || {
                    b.wait();
                    locked_update(&l, Duration::from_secs(30), || rmw_append(&d, i))
                })
            })
            .collect();
        for h in handles {
            match h.join().expect("worker must not panic") {
                Determination::Known(()) => {}
                Determination::Undetermined(why) => {
                    panic!(
                        "locked_update must wait its turn, got Undetermined: {}",
                        why.as_str()
                    )
                }
            }
        }
        assert!(
            all_ids_survive(&data),
            "every id must be present exactly once under the lock: {}",
            std::fs::read_to_string(&data).unwrap_or_default()
        );
    }

    #[test]
    fn locked_update_baseline_bare_closure_loses_updates() {
        // The same closure with no helper: the overlap is real, so at least
        // one of 5 attempts must end with NOT all 8 ids present. Without this
        // the passing test above would be vacuous.
        let mut lost_once = false;
        for _ in 0..5 {
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("list.json");
            assert!(matches!(
                write_json_atomic(&data, &Vec::<usize>::new()),
                Determination::Known(())
            ));
            run_bare(&data);
            if !all_ids_survive(&data) {
                lost_once = true;
                break;
            }
        }
        assert!(
            lost_once,
            "8 overlapping bare read-modify-writes must lose an update in at least 1 of 5 attempts"
        );
    }

    #[test]
    fn locked_update_bounded_wait_is_undetermined_and_changes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("list.json");
        let lock = dir.path().join("list.lock");
        assert!(matches!(
            write_json_atomic(&data, &vec![7usize]),
            Determination::Known(())
        ));
        let before = std::fs::read(&data).unwrap();

        let holder = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock)
            .unwrap();
        holder.lock().expect("the test takes the lock first");

        let called = Arc::new(AtomicBool::new(false));
        let c = called.clone();
        let d = data.clone();
        let t0 = Instant::now();
        let got = locked_update(&lock, Duration::from_millis(200), move || {
            c.store(true, Ordering::SeqCst);
            rmw_append(&d, 99)
        });
        let elapsed = t0.elapsed();

        assert!(
            matches!(got, Determination::Undetermined(_)),
            "a lock not taken within the bound must be Undetermined"
        );
        assert!(
            elapsed < Duration::from_secs(5),
            "bound must be honoured: {elapsed:?}"
        );
        assert!(
            !called.load(Ordering::SeqCst),
            "the closure must not run without the lock"
        );
        assert_eq!(
            std::fs::read(&data).unwrap(),
            before,
            "data file must be unchanged"
        );
        drop(holder);
    }
}
