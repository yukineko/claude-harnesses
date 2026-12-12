//! R5 (fde-multisession): the cross-session evidence barrier.
//!
//! Each running `fde evidence` CMD owns one record file
//! `<state_dir>/targets/<key>/cmd-runs/<run_id>.json` holding `session_id`,
//! `pid` and `started_at` (epoch seconds), written by [`RunRecord::create`]
//! and removed when the guard drops. While ANY live record of a session other
//! than the caller exists, [`check`] denies (a) a git verb that moves the
//! target root (commit/checkout/merge/reset/rebase/stash, plus switch, pull,
//! cherry-pick, revert, am) aimed at the root, (b) a known mutating program
//! (rm, mv, cp, touch, ...) aimed at the root, and (c) an Edit/Write whose
//! path is inside the root. A Bash command that cannot be lexed or has an
//! unresolvable word while it is aimed at the root is denied (CLAUDE.md §3).
//! Output redirects are not classified (known limit; a redirect-only write is
//! not seen).
//!
//! Reading rule: `cmd-runs/` absent (ENOENT) while the target state dir is
//! readable = no records; every other list/read/parse failure = deny. A
//! record whose pid no longer exists is stale and is reaped (file removed).
//! The caller's session id is the payload `session_id`, else the env var; when
//! both are set and differ, or neither is, the caller owns no record (any live
//! record denies).

use std::path::{Path, PathBuf};

use harness_core::verdict::{Determination, Verdict};
use serde::{Deserialize, Serialize};

use crate::ratify;
use crate::state;

const SESSION_ENV: &str = "CLAUDE_CODE_SESSION_ID";
const RUNS_DIR: &str = "cmd-runs";
const REASON: &str = "cross-session barrier";

/// One run record (`cmd-runs/<run_id>.json`).
#[derive(Debug, Serialize, Deserialize)]
struct Record {
    session_id: String,
    pid: u32,
    started_at: u64,
}

/// Guard owning one run record: written on `create`, removed on drop.
#[derive(Debug)]
pub struct RunRecord {
    path: PathBuf,
}

impl RunRecord {
    /// Write this run's record. `Undetermined` when it cannot be written.
    #[track_caller]
    pub fn create(state_dir: &Path, state_key: &str) -> Determination<RunRecord> {
        let dir = state::target_dir(state_dir, state_key).join(RUNS_DIR);
        if let Err(e) = std::fs::create_dir_all(&dir) {
            return Determination::undetermined(format!(
                "{REASON}: cannot create {}: {e}",
                dir.display()
            ));
        }
        let now = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d,
            Err(e) => {
                return Determination::undetermined(format!("{REASON}: clock before epoch: {e}"))
            }
        };
        let pid = std::process::id();
        let path = dir.join(format!("{pid}-{}.json", now.as_nanos()));
        let rec = Record {
            session_id: env_session().unwrap_or_default(),
            pid,
            started_at: now.as_secs(),
        };
        match state::write_json_atomic(&path, &rec) {
            Determination::Known(()) => Determination::known(RunRecord { path }),
            Determination::Undetermined(why) => Determination::undetermined(format!(
                "{REASON}: cannot write the run record: {}",
                why.as_str()
            )),
        }
    }
}

impl Drop for RunRecord {
    fn drop(&mut self) {
        // A record left behind (removal failed) is reaped by pid liveness.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What the gate is judging, with paths already canonicalized by the caller.
pub enum Op<'a> {
    /// Edit/Write/MultiEdit of `path`.
    Edit(&'a Path),
    /// Bash `command` run in `cwd`.
    Bash { cwd: &'a Path, command: &'a str },
}

fn non_blank(s: Option<String>) -> Option<String> {
    s.filter(|v| !v.trim().is_empty())
}

fn env_session() -> Option<String> {
    non_blank(std::env::var(SESSION_ENV).ok())
}

/// The caller's session id, or `None` when undeterminable or contradictory.
fn caller_session(payload_sid: Option<String>) -> Option<String> {
    match (non_blank(payload_sid), env_session()) {
        (Some(p), Some(e)) if p != e => None,
        (Some(p), _) => Some(p),
        (None, e) => e,
    }
}

/// True unless `pid` is determined not to exist (`kill -0` says "No such
/// process"). Any other outcome counts as live (restrictive).
fn pid_live(pid: u32) -> bool {
    match std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .output()
    {
        Ok(o) if o.status.success() => true,
        Ok(o) => !String::from_utf8_lossy(&o.stderr)
            .to_lowercase()
            .contains("no such process"),
        Err(_) => true,
    }
}

const ROOT_MOVING: &[&str] = &[
    "commit",
    "checkout",
    "merge",
    "reset",
    "rebase",
    "stash",
    "switch",
    "pull",
    "cherry-pick",
    "revert",
    "am",
];
const MUTATORS: &[&str] = &[
    "rm", "mv", "cp", "touch", "mkdir", "rmdir", "tee", "ln", "chmod", "chown", "install",
    "truncate", "dd", "patch", "unlink",
];

fn base(w: &str) -> &str {
    w.rsplit('/').next().unwrap_or(w)
}

/// Does `op` move or modify the root `root`? `Err(why)` = cannot classify.
fn hits_root(op: &Op, root: &Path) -> Result<bool, String> {
    match op {
        Op::Edit(p) => Ok(p.starts_with(root)),
        Op::Bash { cwd, command } => {
            let root_s = root.to_string_lossy();
            let aimed = cwd.starts_with(root) || command.contains(root_s.as_ref());
            if !aimed {
                return Ok(false);
            }
            let Some(cmds) = crate::bashwords::simple_commands(command) else {
                return Err("the Bash command cannot be lexed".to_string());
            };
            for words in &cmds {
                let Some(Some(prog)) = words.first() else {
                    return Err("a command word cannot be resolved".to_string());
                };
                let prog = base(prog);
                if prog == "git" {
                    let mut i = 1;
                    while i < words.len() {
                        let Some(w) = words[i].as_deref() else {
                            return Err("a git word cannot be resolved".to_string());
                        };
                        if w == "-C" || w == "-c" || w == "--git-dir" || w == "--work-tree" {
                            i += 2;
                        } else if w.starts_with('-') {
                            i += 1;
                        } else {
                            if ROOT_MOVING.contains(&w) {
                                return Ok(true);
                            }
                            break;
                        }
                    }
                } else if MUTATORS.contains(&prog) || (prog == "sed" && has_in_place(words)) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }
}

fn has_in_place(words: &[Option<String>]) -> bool {
    words
        .iter()
        .flatten()
        .any(|w| w == "-i" || w.starts_with("-i") && !w.starts_with("--") || w == "--in-place")
}

/// Judge `op` against the cross-session records of every registered target.
#[track_caller]
pub fn check(op: &Op, payload_sid: Option<String>, state_dir: &Path) -> Verdict {
    let targets = match ratify::registered_targets(state_dir) {
        Determination::Known(t) => t,
        Determination::Undetermined(why) => {
            return Verdict::undetermined(format!(
                "{REASON}: cannot list registered targets: {}",
                why.as_str()
            ))
        }
    };
    let me = caller_session(payload_sid);
    for t in &targets {
        let dir = state::target_dir(state_dir, &t.state_key);
        if let Err(e) = std::fs::read_dir(&dir) {
            return Verdict::undetermined(format!(
                "{REASON}: target state dir {} is unreadable: {e}",
                dir.display()
            ));
        }
        let runs = dir.join(RUNS_DIR);
        let listing = match std::fs::read_dir(&runs) {
            Ok(l) => l,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                return Verdict::undetermined(format!(
                    "{REASON}: cannot list {}: {e}",
                    runs.display()
                ))
            }
        };
        for entry in listing {
            let path = match entry {
                Ok(en) => en.path(),
                Err(e) => {
                    return Verdict::undetermined(format!(
                        "{REASON}: cannot list {}: {e}",
                        runs.display()
                    ))
                }
            };
            if path.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let rec: Record = match state::read_json(&path) {
                Determination::Known(Some(r)) => r,
                // Vanished between listing and read: its run ended.
                Determination::Known(None) => continue,
                Determination::Undetermined(why) => {
                    return Verdict::undetermined(format!(
                        "{REASON}: unreadable run record {}: {}",
                        path.display(),
                        why.as_str()
                    ))
                }
            };
            if !pid_live(rec.pid) {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            if me.as_deref() != Some(rec.session_id.as_str()) || rec.session_id.is_empty() {
                // A live foreign record exists: only now classify the command.
                match hits_root(op, &t.root) {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(why) => {
                        return Verdict::undetermined(format!(
                            "{REASON}: {why} while aimed at target {}",
                            t.root.display()
                        ))
                    }
                }
                return Verdict::violation(format!(
                    "{REASON}: session `{}` has an evidence CMD running (pid {}, started_at {}) \
                     on target {}; this call would move or modify the root and is denied until \
                     that run ends",
                    rec.session_id,
                    rec.pid,
                    rec.started_at,
                    t.root.display()
                ));
            }
        }
    }
    Verdict::from_findings(Vec::new())
}
