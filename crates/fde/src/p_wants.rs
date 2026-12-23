//! `fde stop-gate` P-wants (wants-order R5): while the
//! `.backlog/wants.toml` of the git work tree holding the Stop payload's `cwd`
//! has a `captured` / `specified` / `ready` want, the stop is blocked for the
//! session that owns the wants — the backlog driver registered for the project,
//! or the session-master of the repo group — however often it is retried and
//! whether or not background tasks are running. A session KNOWN to be neither
//! (driver registry scanned without a record for this project, and the master
//! named and different) is not blocked (visible allow; want e9754ca8). If
//! either probe is undetermined the block stays (CLAUDE.md section 3).
//!
//! Exits: no live want; an explicit user stop (visible allow); a `condukt
//! circuit check` trip whose exit code and verdict agree and whose reason is in
//! [`MEASURED_TRIPS`] (visible allow). Anything that cannot be determined is
//! `Undetermined` (block first, visible allow on `stop_hook_active` re-entry).
//! A `cwd` with no `.git` in any ancestor belongs to no repo: nothing to say.

use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;
use serde::Deserialize;

use crate::p_driver::decide::{Circuit, Obs, Probes};
use crate::p_driver::probes::{scan_registry, Real, Registry};
use crate::stop_gate::Outcome;

/// Circuit trip reasons that rest on a measurement and so are an exit.
const MEASURED_TRIPS: [&str; 3] = ["failure_streak", "budget_over_cap", "stall"];

const HOW_TO_LEAVE: &str = "抜け方: 終わった want は `backlog want done`、取り下げる want は \
    `backlog want drop`（人間の判断が要るものは先に `fde pending add` に積む）。";

/// What P-wants says about this stop.
#[derive(Debug, PartialEq, Eq)]
pub enum Wants {
    /// No live want (or no repo / no wants list).
    Silent,
    Block(String),
    /// A visible allow: an explicit user stop or a measured circuit trip.
    Allow(String),
    Undetermined(String),
}

#[derive(Deserialize)]
struct WantFile {
    #[serde(default, rename = "want")]
    wants: Vec<Want>,
}

#[derive(Deserialize)]
struct Want {
    id: String,
    title: String,
    status: Option<String>,
}

/// The work tree root holding `cwd`; `Known(None)` when no ancestor has `.git`.
fn repo_root(cwd: &Path) -> Result<Option<PathBuf>, String> {
    let cwd = cwd
        .canonicalize()
        .map_err(|e| format!("cannot resolve cwd {}: {e}", cwd.display()))?;
    let mut marked = false;
    for dir in cwd.ancestors() {
        let dot = dir.join(".git");
        match std::fs::symlink_metadata(&dot) {
            Ok(_) => {
                marked = true;
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot inspect {}: {e}", dot.display())),
        }
    }
    if !marked {
        return Ok(None);
    }
    match crate::git::show_toplevel(&cwd) {
        Determination::Known(top) => Ok(Some(top)),
        Determination::Undetermined(why) => {
            Err(format!("git failed in {}: {why:?}", cwd.display()))
        }
    }
}

/// The wants list at `path`. A missing file is an empty list.
fn load(path: &Path) -> Result<Vec<Want>, String> {
    let cannot = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(cannot(e)),
        Ok(_) => {}
    }
    // A FIFO or device would hang the read.
    if !std::fs::metadata(path).map_err(cannot)?.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(cannot)?;
    toml::from_str::<WantFile>(&text)
        .map(|f| f.wants)
        .map_err(|e| format!("cannot parse {}: {e}", path.display()))
}

fn undetermined(why: &str) -> Wants {
    Wants::Undetermined(format!(
        "fde stop-gate (P-wants): 判定不能（wants.toml の残りを確かめられない）: {why}\n{HOW_TO_LEAVE}"
    ))
}

/// Evaluate P-wants. `cwd` is the Stop payload's `cwd`.
pub fn evaluate(cwd: Option<&str>, session: Option<&str>, user_stop: bool) -> Wants {
    let result = evaluate_inner(cwd, session, user_stop);
    match result {
        // An explicit user stop is honored even when the list is unreadable,
        // visibly.
        Wants::Undetermined(m) if user_stop => Wants::Allow(format!(
            "fde stop-gate (P-wants): the user explicitly asked to stop, so this stop is \
             allowed although wants could not be checked.\n{m}"
        )),
        other => other,
    }
}

fn evaluate_inner(cwd: Option<&str>, session: Option<&str>, user_stop: bool) -> Wants {
    let Some(cwd) = cwd.filter(|c| Path::new(c).is_absolute()) else {
        return undetermined("the Stop payload has no absolute `cwd`");
    };
    let root = match repo_root(Path::new(cwd)) {
        Ok(Some(root)) => root,
        Ok(None) => return Wants::Silent,
        Err(why) => return undetermined(&why),
    };
    let wants = match load(&root.join(".backlog").join("wants.toml")) {
        Ok(w) => w,
        Err(why) => return undetermined(&why),
    };
    let mut live = Vec::new();
    let mut unknown = Vec::new();
    for w in &wants {
        match w.status.as_deref() {
            Some("captured" | "specified" | "ready") => live.push(format!(
                "- {} [{}] {}",
                w.id,
                w.status.as_deref().unwrap_or_default(),
                w.title
            )),
            Some("queued" | "done" | "dropped") => {}
            other => unknown.push(format!("want {} has status {other:?}", w.id)),
        }
    }
    if live.is_empty() {
        return if unknown.is_empty() {
            Wants::Silent
        } else {
            undetermined(&unknown.join("; "))
        };
    }
    let list = live.join("\n");
    if user_stop {
        return Wants::Allow(format!(
            "fde stop-gate (P-wants): the user explicitly asked to stop, so this stop is \
             allowed although wants remain:\n{list}"
        ));
    }
    let Some(session) = session.filter(|s| !s.is_empty()) else {
        return undetermined(&format!(
            "no session_id, so the circuit breaker cannot be asked; wants remain:\n{list}"
        ));
    };
    let mut attribution_note: Option<String> = None;
    match attribution(&root, session) {
        Attribution::Neither(note) => {
            return Wants::Allow(format!(
                "fde stop-gate (P-wants): this session is neither the registered backlog \
                 driver for the project nor the session-master, so the wants are not its \
                 to clear ({note}); wants remain:\n{list}"
            ))
        }
        // Owner, or not knowable: today's block (circuit check below), also
        // on re-entry. The reason is only for the human, so it is not dropped
        // silently: the Block text below names the wants; the attribution
        // failure is appended to it.
        Attribution::Owner => {}
        Attribution::Undetermined(why) => attribution_note = Some(why),
    }
    let mut probes = Real {
        session: session.to_owned(),
    };
    match probes.circuit(&root.to_string_lossy()) {
        Obs::Known(Circuit::Continue) => {
            let why = attribution_note
                .map(|n| format!("\n(このセッションが driver / master か判定不能: {n})"))
                .unwrap_or_default();
            Wants::Block(format!(
                "fde stop-gate (P-wants): wants が残っているので停止できない:\n{list}\n{HOW_TO_LEAVE}{why}"
            ))
        }
        Obs::Known(Circuit::Trip(reason)) if MEASURED_TRIPS.contains(&reason.as_str()) => {
            Wants::Allow(format!(
                "fde stop-gate (P-wants): circuit breaker tripped ({reason}), so this stop is \
                 allowed although wants remain:\n{list}"
            ))
        }
        Obs::Known(Circuit::Trip(reason)) => undetermined(&format!(
            "circuit check tripped with `{reason}`, not a measured reason; wants remain:\n{list}"
        )),
        Obs::Unknown(why) => undetermined(&format!(
            "circuit check failed: {why}; wants remain:\n{list}"
        )),
    }
}

/// Whether this session owns the wants block.
enum Attribution {
    /// The registered backlog driver for the project, or the session-master.
    Owner,
    /// Known to be neither (registry scanned, master named and different).
    Neither(String),
    Undetermined(String),
}

/// Whether the driver record `project` names the repo at `root`: the same
/// path, or the same git common dir (a driver in another work tree of the
/// repo). `project` comes from THIS session's own driver record (the registry
/// scan keeps only `<session>.driver`; other sessions' records are never
/// compared). A project directory that does not exist (NotFound) cannot be
/// compared, so it is undetermined, not "a different repo" (want 83bc6c92,
/// review R65-5); any other failure to compare is undetermined too.
fn same_repo(project: &str, root: &Path) -> Result<bool, String> {
    let p = Path::new(project);
    if p == root {
        return Ok(true);
    }
    match p.canonicalize() {
        Ok(c) if c == root => return Ok(true),
        Ok(_) => {}
        Err(e) => return Err(format!("cannot resolve driver project {project}: {e}")),
    }
    match (crate::git::common_dir(p), crate::git::common_dir(root)) {
        (Determination::Known(a), Determination::Known(b)) => Ok(a == b),
        (Determination::Undetermined(why), _) | (_, Determination::Undetermined(why)) => Err(
            format!("git common dir of {project} or {}: {why:?}", root.display()),
        ),
    }
}

/// Attribute the wants block (want e9754ca8): only the driver registered for
/// this project or the session-master owns it. Everything that cannot be read
/// is `Undetermined`, which keeps the block.
fn attribution(root: &Path, session: &str) -> Attribution {
    let drivers = harness_core::config::base_dir("backlog").join("drivers");
    let projects = match scan_registry(&drivers, session) {
        Registry::Projects(p) => p,
        Registry::Unknown(why) => {
            return Attribution::Undetermined(format!(
                "driver registry {}: {why}",
                drivers.display()
            ))
        }
    };
    for p in &projects {
        match same_repo(p, root) {
            Ok(true) => return Attribution::Owner,
            Ok(false) => {}
            Err(why) => return Attribution::Undetermined(why),
        }
    }
    match crate::owner::master_of(root) {
        Ok(m) if m == session => Attribution::Owner,
        Ok(m) => Attribution::Neither(format!("session-master is {m}")),
        Err(why) => Attribution::Undetermined(format!("session-master: {why}")),
    }
}

/// Fold P-wants into the combined outcome of the other predicates. A block of
/// either side stays a block, and an undetermined answer outranks every allow.
pub fn fold(prior: Outcome, wants: Wants) -> Outcome {
    match wants {
        Wants::Silent => prior,
        Wants::Block(w) => match prior {
            Outcome::Block(r) | Outcome::Undetermined(r) => Outcome::Block(format!("{r}\n{w}")),
            Outcome::Allow | Outcome::Notice(_) | Outcome::Advisory(_) => Outcome::Block(w),
        },
        Wants::Allow(w) => match prior {
            Outcome::Allow => Outcome::Notice(w),
            Outcome::Notice(n) => Outcome::Notice(format!("{n}\n{w}")),
            Outcome::Advisory(n) => Outcome::Advisory(format!("{n}\n{w}")),
            blocked @ (Outcome::Block(_) | Outcome::Undetermined(_)) => blocked,
        },
        Wants::Undetermined(w) => match prior {
            Outcome::Block(r) => Outcome::Block(format!("{r}\n{w}")),
            Outcome::Allow => Outcome::Undetermined(w),
            Outcome::Undetermined(r) | Outcome::Notice(r) | Outcome::Advisory(r) => {
                Outcome::Undetermined(format!("{r}\n{w}"))
            }
        },
    }
}
