//! want 216df6c4: the record `fde deliver` leaves in the target itself, under
//! `<target root>/docs/specs/fde/<spec-id>/`: `spec.toml` (the ratified bytes),
//! `traceability.csv` (the bytes of the `--out` copy) and, for a delegated
//! ratification, `verdict.json` (the bytes the ratification was taken on).
//! Nothing is written outside the target's own work tree, and nothing is
//! committed. The files are written by `write_all`, together with `--out`.

use std::path::{Path, PathBuf};

use super::{refuse, undet, Res};
use crate::delegate::{self, Delegation};
use crate::state;

/// What goes into the target besides the trace.
pub(super) struct Record {
    pub id: String,
    pub spec: Vec<u8>,
    pub verdict: Option<Vec<u8>>,
}

impl Record {
    /// `id` becomes one directory name below the target, so anything that
    /// could name another place is refused. The verdict is the stored copy and
    /// must still be the one the ratification recorded.
    pub(super) fn new(
        id: &str,
        spec: &[u8],
        delegated: Option<&Delegation>,
        state_dir: &Path,
        state_key: &str,
    ) -> Res<Self> {
        if id.is_empty() || id.starts_with('.') || id.contains(['/', '\\']) || id.contains("..") {
            return refuse(format!(
                "the spec id {id:?} cannot be used as a directory name under docs/specs/fde \
                 (it is empty, starts with '.', or contains '/', '\\' or '..'); nothing was written"
            ));
        }
        let verdict = match delegated {
            None => None,
            Some(d) => {
                let path = state::target_dir(state_dir, state_key).join(delegate::VERDICT_FILE);
                let bytes = std::fs::read(&path)
                    .or_else(|e| undet(format!("cannot read {}: {e}", path.display())))?;
                if crate::ratify::fingerprint(&bytes) != d.verdict_sha256 {
                    return undet(format!("{} is not the recorded verdict", path.display()));
                }
                Some(bytes)
            }
        };
        Ok(Self {
            id: id.to_owned(),
            spec: spec.to_vec(),
            verdict,
        })
    }

    /// The files of the record: name below its directory and bytes.
    pub(super) fn files<'a>(&'a self, trace: &'a [u8]) -> Vec<(&'static str, &'a [u8])> {
        let mut out = vec![
            ("spec.toml", self.spec.as_slice()),
            ("traceability.csv", trace),
        ];
        if let Some(v) = &self.verdict {
            out.push(("verdict.json", v.as_slice()));
        }
        out
    }

    /// Whether every one of `untracked` (relative to `root`) is a file of this
    /// record with exactly the bytes this delivery writes: what an earlier
    /// delivery left and nobody committed yet. Anything else, including a file
    /// that cannot be read, is not.
    pub(super) fn covers(&self, root: &Path, trace: &[u8], untracked: &[String]) -> Res<bool> {
        let (dir, _) = self.place(root)?;
        let files = self.files(trace);
        Ok(untracked.iter().all(|rel| {
            let path = root.join(rel);
            files.iter().any(|(name, bytes)| {
                path == dir.join(name)
                    && std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file())
                    && std::fs::read(&path).is_ok_and(|b| b == *bytes)
            })
        }))
    }

    /// The record's directory and the directories that have to be created for
    /// it (outermost first). Every existing component must be a real directory
    /// of this work tree: a symlink or a nested repository would put the record
    /// somewhere else.
    pub(super) fn place(&self, root: &Path) -> Res<(PathBuf, Vec<PathBuf>)> {
        let mut dir = root.to_path_buf();
        let mut missing = Vec::new();
        for name in ["docs", "specs", "fde", self.id.as_str()] {
            dir.push(name);
            match std::fs::symlink_metadata(&dir) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing.push(dir.clone()),
                Err(e) => return undet(format!("cannot inspect {}: {e}", dir.display())),
                Ok(m) if m.file_type().is_dir() => {
                    let git = dir.join(".git");
                    match std::fs::symlink_metadata(&git) {
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => return undet(format!("cannot inspect {}: {e}", git.display())),
                        Ok(_) => {
                            return refuse(format!(
                                "{} is another repository; nothing was written",
                                dir.display()
                            ))
                        }
                    }
                }
                Ok(_) => {
                    return refuse(format!(
                        "{} exists and is not a directory (or is a symlink); nothing was written",
                        dir.display()
                    ))
                }
            }
        }
        Ok((dir, missing))
    }
}
