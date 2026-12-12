//! The private per-invocation TMPDIR and the stderr warning helper used by
//! confined evidence runs (moved verbatim out of `evidence.rs`; no behaviour change).

use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;

#[cfg(test)]
use super::seam;


/// Print a warning on stderr (a failed stderr write changes nothing).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn warn(msg: &str) {
    use std::io::Write as _;
    #[cfg(test)]
    seam::WARNINGS.with(|w| w.borrow_mut().push(msg.to_owned()));
    let _ = writeln!(std::io::stderr(), "fde: warning: {msg}");
}

/// Create the private per-invocation TMPDIR (mode 0700) under the parent
/// temp dir. Any failure is `Undetermined`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[track_caller]
pub(super) fn make_private_tmp() -> Determination<PathBuf> {
    use std::os::unix::fs::DirBuilderExt as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut last = None;
    for _ in 0..16 {
        let dir = parent.join(format!(
            "fde-evidence-{}-{nanos}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => return Determination::known(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => {
                return Determination::undetermined(format!(
                    "the private TMPDIR {} for the evidence CMD cannot be created: {e}",
                    dir.display()
                ))
            }
        }
    }
    Determination::undetermined(format!(
        "no fresh private TMPDIR for the evidence CMD could be created under {}: {}",
        parent.display(),
        last.map(|e| e.to_string()).unwrap_or_default()
    ))
}

/// Remove the private TMPDIR. Tests may make this fail through [`seam`].
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(super) fn remove_private_tmp(dir: &Path) -> std::io::Result<()> {
    #[cfg(test)]
    if seam::FAIL_REMOVE.with(std::cell::Cell::get) {
        return Err(std::io::Error::other(
            "removal failure injected by a unit test",
        ));
    }
    std::fs::remove_dir_all(dir)
}
