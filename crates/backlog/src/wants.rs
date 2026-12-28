//! `backlog want`: the wants list (docs/specs/wants-list.md §4, §5, §8).
//!
//! The store is the git-tracked `.backlog/wants.toml` of the CURRENT checkout,
//! a separate file with a separate [`Want`] type from `tasks.toml`'s `Task`
//! (so `backlog add`'s repro gate is untouched). Writes go through the same
//! primary-working-tree refusal and the same `<file>.lock` mechanics as
//! tasks.toml (`wants.toml.lock`). Exit codes: 0 ok, 2 = could not determine
//! or could not write (lock unavailable, corrupt/unreadable store, refused
//! location). A read that fails is never rendered as an empty list.

use crate::store::try_acquire_tasks_lock;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const STATUS_CAPTURED: &str = "captured";
pub const STATUS_READY: &str = "ready";
pub const STATUS_SPECIFIED: &str = "specified";
pub const STATUS_QUEUED: &str = "queued";
pub const STATUS_DONE: &str = "done";
pub const STATUS_DROPPED: &str = "dropped";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Want {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    /// "p0" | "p1" | "p2"; empty = unprioritised (sorts after p2).
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub project: String,
    pub status: String,
    pub captured_at: i64,
    /// Draft done criteria (`want specify --criteria`); never adopted.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub criteria: String,
    /// Why no test can be written (`want specify --untestable`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub untestable: String,
    /// The RED command observed failing at `want ready`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub repro_test: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub drop_reason: String,
    /// The backlog task id once promoted.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub task_id: String,
    /// Why the last promote was refused.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub last_error: String,
    /// The D record that closed an untestable want (`want done --decision-record`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub decision_record: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct WantFile {
    #[serde(default, rename = "want")]
    wants: Vec<Want>,
}

/// `wants.toml` next to the resolved `tasks.toml`.
pub fn wants_path(tasks_path: &Path) -> PathBuf {
    tasks_path.with_file_name("wants.toml")
}

/// Read the store. A missing file is a genuinely empty list; any other IO
/// failure or a parse failure is `Err` (never an empty list).
fn load(path: &Path) -> Result<Vec<Want>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    toml::from_str::<WantFile>(&text)
        .map(|f| f.wants)
        .map_err(|e| format!("cannot parse {}: {e}", path.display()))
}

/// Per-status counts of the wants list for the R7 status mirror. `None` =
/// undetermined: the file is missing OR unreadable/unparseable. Never an empty
/// map standing in for "could not read" (CLAUDE.md §3).
pub fn status_counts(tasks_path: &Path) -> Option<std::collections::BTreeMap<String, u64>> {
    let path = wants_path(tasks_path);
    if !path.exists() {
        return None;
    }
    let wants = load(&path).ok()?;
    let mut counts = std::collections::BTreeMap::new();
    for w in wants {
        *counts.entry(w.status).or_insert(0u64) += 1;
    }
    Some(counts)
}

fn save(path: &Path, wants: Vec<Want>) -> Result<(), String> {
    use std::io::Write;
    let text = toml::to_string(&WantFile { wants }).map_err(|e| format!("serialize: {e}"))?;
    let mut tmp = path.as_os_str().to_os_string();
    tmp.push(format!(".tmp.{}", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let res = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {e}", path.display()));
    }
    Ok(())
}

fn prio_rank(p: &str) -> u8 {
    match p {
        "p0" => 0,
        "p1" => 1,
        "p2" => 2,
        _ => 3,
    }
}

#[derive(clap::Subcommand)]
pub enum WantAction {
    /// Capture a want (status `captured`). Needs no repro test.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "")]
        notes: String,
        /// p0 | p1 | p2
        #[arg(long)]
        priority: Option<String>,
        #[arg(long, default_value = "")]
        project: String,
    },
    /// One line per want: id, status, priority, title.
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        project: Option<String>,
    },
    /// JSON of the next ready want, or {"want":null}.
    Next {
        #[arg(long)]
        project: Option<String>,
    },
    /// captured -> specified: store draft criteria (--criteria FILE) or an
    /// untestable reason (--untestable REASON); exactly one.
    Specify {
        id: String,
        #[arg(long)]
        criteria: Option<PathBuf>,
        #[arg(long)]
        untestable: Option<String>,
    },
    /// -> ready, only when CMD FAILS behaviourally (same runner as `add`).
    Ready {
        id: String,
        #[arg(long = "repro-test")]
        repro_test: String,
    },
    /// ready -> queued via the ordinary `backlog add --repro-test` gate
    /// (p1, tag `want:<ID>`); `--next` picks one ready want, and only when
    /// `backlog next` is a p2 issue or nothing.
    Promote {
        id: Option<String>,
        #[arg(long)]
        next: bool,
    },
    /// queued -> done; or, with --decision-record REF, an untestable
    /// specified want -> done (its oracle is the human review of REF).
    Done {
        id: String,
        #[arg(long)]
        decision_record: Option<String>,
    },
    /// -> dropped (reason required).
    Drop {
        id: String,
        #[arg(long)]
        reason: String,
    },
}

/// Reduce a `want add --project` value to what is stored (see [`add`]).
///
/// A value is path-like when it starts with `.` / `/` / `~` or contains a path
/// separator (`sub/dir`); only a bare single name is stored as given. `~` is
/// expanded with the RECORDING process's HOME, never stored literally.
fn resolve_record_project(project: &str) -> Result<String, String> {
    let path_like = project.starts_with('.')
        || project.starts_with('/')
        || project.starts_with('~')
        || project.contains('/');
    if !path_like {
        return Ok(project.to_string());
    }
    let expanded = harness_core::config::expand_tilde(project);
    let was_absolute = expanded.is_absolute();
    let abs = if was_absolute {
        expanded
    } else if project.starts_with('~') && project != "~" && !project.starts_with("~/") {
        // `~user` style: not expandable here; cwd-joining it would invent a path.
        return Err(format!(
            "--project {project} cannot be expanded (only ~ and ~/ are)"
        ));
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(expanded),
            Err(e) => {
                return Err(format!(
                    "--project {project} is relative and the current directory is unreadable: {e}"
                ))
            }
        }
    };
    match std::fs::symlink_metadata(&abs) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && was_absolute => {
            // Absolute (possibly `~`-expanded) but absent: store the expanded
            // absolute path, never the literal `~`.
            return Ok(abs.to_string_lossy().into_owned());
        }
        Err(e) => {
            return Err(format!(
                "--project {project} resolves to {} which cannot be read: {e}",
                abs.display()
            ));
        }
        Ok(_) => {}
    }
    match crate::store::canonical_project_id(&abs).require() {
        harness_core::verdict::Required::Determined(id) => Ok(id.to_string_lossy().into_owned()),
        harness_core::verdict::Required::Blocked(undet) => Err(format!(
            "--project {project} ({}) has no determinable repository identity: {}",
            abs.display(),
            undet.as_str()
        )),
    }
}

/// Run a `want` subcommand against the store beside `tasks_path`; returns the
/// process exit code.
pub fn dispatch(tasks_path: &Path, action: WantAction, now: i64) -> i32 {
    match action {
        WantAction::Add {
            title,
            notes,
            priority,
            project,
        } => add(
            tasks_path,
            &title,
            &notes,
            priority.as_deref(),
            &project,
            now,
        ),
        WantAction::List { status, project: _ } => list(tasks_path, status.as_deref()),
        WantAction::Next { project: _ } => next(tasks_path),
        WantAction::Specify {
            id,
            criteria,
            untestable,
        } => specify(tasks_path, &id, criteria.as_deref(), untestable.as_deref()),
        WantAction::Ready { id, repro_test } => ready(tasks_path, &id, &repro_test, now),
        WantAction::Promote { id, next } => match (id, next) {
            (Some(id), false) => promote(tasks_path, &id),
            (None, true) => promote_next(tasks_path),
            _ => {
                eprintln!("want promote: give exactly one of ID or --next");
                2
            }
        },
        WantAction::Done {
            id,
            decision_record: None,
        } => transition(tasks_path, "done", &id, &[STATUS_QUEUED], |w| {
            w.status = STATUS_DONE.into();
        }),
        WantAction::Done {
            id,
            decision_record: Some(r),
        } => done_untestable(tasks_path, &id, &r),
        WantAction::Drop { id, reason } => drop_want(tasks_path, &id, &reason),
    }
}

/// `want add`. Returns the process exit code.
///
/// The recorded `project` is fixed at RECORD time (review R72-1): a path-like
/// value (`.`, `./x`, `../repo`, `sub/dir`, `~/x`, `/abs`; anything starting
/// with `.`/`/`/`~` or containing a `/`) is resolved at record time: `~` is
/// expanded with THIS process's HOME, a relative path against THIS process's
/// cwd, and an existing path is reduced to its canonical repo identity
/// (`store::canonical_project_id`). A relative path that cannot be resolved is
/// refused (storing it would let the claiming cwd decide what it means). A
/// bare single name is stored as given. An absolute (or `~`-expanded) path that
/// does not exist is stored as the expanded absolute path, never the literal
/// `~`: it is no longer reinterpreted by the claimer's HOME and can only match
/// by raw comparison or once it exists and canonicalizes at claim time.
pub fn add(
    tasks_path: &Path,
    title: &str,
    notes: &str,
    priority: Option<&str>,
    project: &str,
    now: i64,
) -> i32 {
    let project = match resolve_record_project(project) {
        Ok(p) => p,
        Err(why) => {
            eprintln!("want add: REFUSED, nothing written ({why})");
            return 2;
        }
    };
    let project = project.as_str();
    let path = wants_path(tasks_path);
    if let Some(p) = priority {
        if !matches!(p, "p0" | "p1" | "p2") {
            eprintln!("want add: REFUSED, nothing written (--priority must be p0, p1 or p2)");
            return 2;
        }
    }
    if title.trim().is_empty() {
        eprintln!("want add: REFUSED, nothing written (--title is empty)");
        return 2;
    }
    if let Err(why) = harness_core::primary_tree::refuse_if_primary(&path, "want add") {
        eprintln!("{why}");
        return 2;
    }
    if let Some(dir) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            eprintln!(
                "want add: nothing written (cannot create {}: {e})",
                dir.display()
            );
            return 2;
        }
    }
    let Some(_guard) = try_acquire_tasks_lock(&path) else {
        eprintln!(
            "want add: REFUSED, nothing written (could not acquire {}.lock; no unlocked write)",
            path.display()
        );
        return 2;
    };
    let mut wants = match load(&path) {
        Ok(w) => w,
        Err(why) => {
            eprintln!("want add: REFUSED, nothing written ({why})");
            return 2;
        }
    };
    let id = crate::task::new_id(title, now);
    wants.push(Want {
        id: id.clone(),
        title: title.to_string(),
        notes: notes.to_string(),
        priority: priority.unwrap_or("").to_string(),
        project: project.to_string(),
        status: STATUS_CAPTURED.to_string(),
        captured_at: now,
        ..Want::default()
    });
    if let Err(why) = save(&path, wants) {
        eprintln!("want add: nothing written ({why})");
        return 2;
    }
    // Verify the write landed.
    match load(&path) {
        Ok(w) if w.iter().any(|x| x.id == id) => {}
        _ => {
            eprintln!("want add: write could not be confirmed on disk");
            return 2;
        }
    }
    println!("added want: {id}");
    0
}

/// `want list [--status S]`.
pub fn list(tasks_path: &Path, status: Option<&str>) -> i32 {
    let path = wants_path(tasks_path);
    let wants = match load(&path) {
        Ok(w) => w,
        Err(why) => {
            eprintln!("want list: {why}");
            return 2;
        }
    };
    for w in wants
        .iter()
        .filter(|w| status.is_none_or(|s| w.status == s))
    {
        let prio = if w.priority.is_empty() {
            "-"
        } else {
            &w.priority
        };
        println!("{}\t{}\t{}\t{}", w.id, w.status, prio, w.title);
    }
    0
}

/// `want next`: JSON of the first `ready` want, or `{"want":null}`.
pub fn next(tasks_path: &Path) -> i32 {
    let path = wants_path(tasks_path);
    let wants = match load(&path) {
        Ok(w) => w,
        Err(why) => {
            eprintln!("want next: {why}");
            return 2;
        }
    };
    let pick = wants
        .iter()
        .filter(|w| w.status == STATUS_READY)
        .min_by_key(|w| (prio_rank(&w.priority), w.captured_at));
    match pick {
        Some(w) => match serde_json::to_string(&serde_json::json!({ "want": w })) {
            Ok(s) => {
                println!("{s}");
                0
            }
            Err(e) => {
                eprintln!("want next: cannot render: {e}");
                2
            }
        },
        None => {
            println!("{{\"want\":null}}");
            0
        }
    }
}

/// Locked read-modify-write of one want. Unknown id, unreadable store, lock
/// failure, primary tree or a refusing `f` all exit 2 with nothing written.
fn mutate<F>(tasks_path: &Path, cmd: &str, id: &str, f: F) -> i32
where
    F: FnOnce(&mut Want) -> Result<(), String>,
{
    let path = wants_path(tasks_path);
    if let Err(why) = harness_core::primary_tree::refuse_if_primary(&path, &format!("want {cmd}")) {
        eprintln!("{why}");
        return 2;
    }
    let Some(_guard) = try_acquire_tasks_lock(&path) else {
        eprintln!(
            "want {cmd}: REFUSED, nothing written (could not acquire {}.lock; no unlocked write)",
            path.display()
        );
        return 2;
    };
    let mut wants = match load(&path) {
        Ok(w) => w,
        Err(why) => {
            eprintln!("want {cmd}: REFUSED, nothing written ({why})");
            return 2;
        }
    };
    let Some(w) = wants.iter_mut().find(|w| w.id == id) else {
        eprintln!("want {cmd}: REFUSED, nothing written (unknown want id {id})");
        return 2;
    };
    if let Err(why) = f(w) {
        eprintln!("want {cmd}: REFUSED, nothing written ({why})");
        return 2;
    }
    if let Err(why) = save(&path, wants) {
        eprintln!("want {cmd}: nothing written ({why})");
        return 2;
    }
    println!("want {cmd}: {id}");
    0
}

fn require_status(w: &Want, allowed: &[&str]) -> Result<(), String> {
    if allowed.contains(&w.status.as_str()) {
        Ok(())
    } else {
        Err(format!(
            "want {} is {}, needs one of {allowed:?}",
            w.id, w.status
        ))
    }
}

fn transition(
    tasks_path: &Path,
    cmd: &str,
    id: &str,
    allowed: &[&str],
    set: impl FnOnce(&mut Want),
) -> i32 {
    mutate(tasks_path, cmd, id, |w| {
        require_status(w, allowed)?;
        set(w);
        Ok(())
    })
}

/// `want done ID --decision-record REF`: closes a want only when it is
/// `specified` AND carries an `--untestable` reason. Anything else (empty
/// REF, criteria-specified, captured, ready, queued) is refused with no write.
fn done_untestable(tasks_path: &Path, id: &str, record: &str) -> i32 {
    let record = record.trim();
    if record.is_empty() {
        eprintln!("want done: REFUSED, nothing written (--decision-record is empty)");
        return 2;
    }
    mutate(tasks_path, "done", id, |w| {
        require_status(w, &[STATUS_SPECIFIED])?;
        if w.untestable.trim().is_empty() {
            return Err(format!(
                "want {} has done criteria, not an --untestable reason; it closes through ready/promote",
                w.id
            ));
        }
        w.status = STATUS_DONE.into();
        w.decision_record = record.to_string();
        Ok(())
    })
}

/// `want specify ID --criteria FILE | --untestable REASON`.
pub fn specify(
    tasks_path: &Path,
    id: &str,
    criteria: Option<&Path>,
    untestable: Option<&str>,
) -> i32 {
    let (crit, untest) = match (criteria, untestable) {
        (Some(f), None) => match std::fs::read_to_string(f) {
            Ok(t) if !t.trim().is_empty() => (t, String::new()),
            Ok(_) => {
                eprintln!(
                    "want specify: REFUSED, nothing written ({} is empty)",
                    f.display()
                );
                return 2;
            }
            Err(e) => {
                eprintln!(
                    "want specify: REFUSED, nothing written (cannot read {}: {e})",
                    f.display()
                );
                return 2;
            }
        },
        (None, Some(r)) if !r.trim().is_empty() => (String::new(), r.to_string()),
        _ => {
            eprintln!("want specify: REFUSED, give exactly one non-empty --criteria FILE or --untestable REASON");
            return 2;
        }
    };
    transition(
        tasks_path,
        "specify",
        id,
        &[STATUS_CAPTURED, STATUS_SPECIFIED],
        |w| {
            w.criteria = crit;
            w.untestable = untest;
            w.status = STATUS_SPECIFIED.into();
        },
    )
}

/// `want ready ID --repro-test CMD`: ready only on a behavioural FAIL of CMD,
/// judged by the same runner/allowlist as `backlog add --repro-test`.
pub fn ready(tasks_path: &Path, id: &str, cmd: &str, now: i64) -> i32 {
    let allowed = [STATUS_CAPTURED, STATUS_SPECIFIED];
    match load(&wants_path(tasks_path)) {
        Err(why) => {
            eprintln!("want ready: REFUSED, nothing written ({why})");
            return 2;
        }
        Ok(ws) => match ws.iter().find(|w| w.id == id) {
            None => {
                eprintln!("want ready: REFUSED, nothing written (unknown want id {id})");
                return 2;
            }
            Some(w) => {
                if let Err(why) = require_status(w, &allowed) {
                    eprintln!("want ready: REFUSED, nothing written ({why})");
                    return 2;
                }
            }
        },
    }
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("want ready: REFUSED, nothing written (no cwd: {e})");
            return 2;
        }
    };
    let repro = crate::evidence::run_repro(&cwd, cmd, now);
    if repro.outcome != crate::task::REPRO_REPRODUCED {
        eprintln!(
            "want ready: REFUSED, nothing written (repro outcome {}: {})",
            repro.outcome, repro.detail
        );
        return 2;
    }
    mutate(tasks_path, "ready", id, |w| {
        require_status(w, &allowed)?;
        w.repro_test = cmd.to_string();
        w.status = STATUS_READY.into();
        Ok(())
    })
}

/// `want drop ID --reason R`.
pub fn drop_want(tasks_path: &Path, id: &str, reason: &str) -> i32 {
    if reason.trim().is_empty() {
        eprintln!("want drop: REFUSED, nothing written (--reason is empty)");
        return 2;
    }
    transition(
        tasks_path,
        "drop",
        id,
        &[
            STATUS_CAPTURED,
            STATUS_SPECIFIED,
            STATUS_READY,
            STATUS_QUEUED,
        ],
        |w| {
            w.drop_reason = reason.to_string();
            w.status = STATUS_DROPPED.into();
        },
    )
}

fn tagged_tasks(tasks_path: &Path, tag: &str) -> Result<Vec<crate::task::Task>, String> {
    crate::store::list(tasks_path, Some(tag), None, None)
        .map_err(|e| format!("cannot read tasks.toml: {e}"))
}

/// Max weight among pending p1 tasks, plus 1: the promoted task leads its tier.
fn p1_lead_weight(tasks_path: &Path) -> Result<f64, String> {
    let all = crate::store::list(tasks_path, Some("p1"), None, None)
        .map_err(|e| format!("cannot read tasks.toml: {e}"))?;
    let max = all
        .iter()
        .filter(|t| t.status == crate::task::STATUS_PENDING)
        .fold(0.0_f64, |m, t| m.max(t.weight));
    Ok(max + 1.0)
}

/// File the task through the real `backlog add --repro-test` (the ordinary
/// repro gate; no bypass). A refusal is returned as `Err(stderr tail)`.
/// The id write-back into the RED test's `#[ignore]` is skipped on this path
/// (backlog 4f40bb15): a want's RED has no `#[ignore]`, so its absence is the
/// expected case, not an error. Store write failures still fail the add.
fn file_task(w: &Want, tag: &str, weight: f64) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate backlog: {e}"))?;
    let project = if w.project.is_empty() {
        std::env::current_dir()
            .map_err(|e| format!("no cwd: {e}"))?
            .to_string_lossy()
            .into_owned()
    } else {
        w.project.clone()
    };
    let notes = format!("{}\n(promoted from want {})", w.notes, w.id);
    let out = std::process::Command::new(exe)
        .args(["add", "--title", &w.title, "--project", &project])
        .args([
            "--priority",
            "p1",
            "--tag",
            tag,
            "--repro-test",
            &w.repro_test,
        ])
        .args(["--weight", &weight.to_string(), "--notes", &notes])
        .env(crate::red_writeback::SKIP_ENV, "1")
        .output()
        .map_err(|e| format!("cannot run backlog add: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(&out.stderr);
    let tail: String = err
        .trim()
        .chars()
        .rev()
        .take(500)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Err(format!("backlog add refused ({}): {tail}", out.status))
}

/// `want promote ID`. Idempotent on the `want:<ID>` tag.
pub fn promote(tasks_path: &Path, id: &str) -> i32 {
    match promote_task(tasks_path, id) {
        Ok((msg, _)) => {
            println!("{msg}");
            0
        }
        Err(code) => code,
    }
}

/// [`promote`] without the stdout line: `Ok((message, task id))`, or the exit
/// code after the reason was printed to stderr.
fn promote_task(tasks_path: &Path, id: &str) -> Result<(String, String), i32> {
    let path = wants_path(tasks_path);
    if let Err(why) = harness_core::primary_tree::refuse_if_primary(&path, "want promote") {
        eprintln!("{why}");
        return Err(2);
    }
    let Some(_guard) = try_acquire_tasks_lock(&path) else {
        eprintln!(
            "want promote: REFUSED, nothing written (could not acquire {}.lock)",
            path.display()
        );
        return Err(2);
    };
    let mut wants = match load(&path) {
        Ok(w) => w,
        Err(why) => {
            eprintln!("want promote: REFUSED, nothing written ({why})");
            return Err(2);
        }
    };
    let Some(idx) = wants.iter().position(|w| w.id == id) else {
        eprintln!("want promote: REFUSED, nothing written (unknown want id {id})");
        return Err(2);
    };
    if wants[idx].status == STATUS_QUEUED {
        let task_id = wants[idx].task_id.clone();
        return Ok((format!("want promote: {id} already queued"), task_id));
    }
    if let Err(why) = require_status(&wants[idx], &[STATUS_READY]) {
        eprintln!("want promote: REFUSED, nothing written ({why})");
        return Err(2);
    }
    let tag = format!("want:{id}");
    let existing = match tagged_tasks(tasks_path, &tag) {
        Ok(t) => t,
        Err(why) => {
            eprintln!("want promote: REFUSED, nothing written ({why})");
            return Err(2);
        }
    };
    if existing.is_empty() {
        let weight = match p1_lead_weight(tasks_path) {
            Ok(w) => w,
            Err(why) => {
                eprintln!("want promote: REFUSED, nothing written ({why})");
                return Err(2);
            }
        };
        if let Err(why) = file_task(&wants[idx], &tag, weight) {
            wants[idx].last_error = why.clone();
            if let Err(e) = save(&path, wants) {
                eprintln!("want promote: last_error not recorded ({e})");
            }
            eprintln!("want promote: REFUSED, want stays ready ({why})");
            return Err(2);
        }
    }
    let task_id = match tagged_tasks(tasks_path, &tag) {
        Ok(t) if !t.is_empty() => t[0].id.clone(),
        _ => {
            eprintln!("want promote: cannot reconcile a task tagged {tag}; want not queued");
            return Err(2);
        }
    };
    wants[idx].status = STATUS_QUEUED.into();
    wants[idx].task_id = task_id.clone();
    wants[idx].last_error.clear();
    if let Err(why) = save(&path, wants) {
        eprintln!("want promote: task {task_id} exists but want not updated ({why})");
        return Err(2);
    }
    Ok((format!("want promote: {id} -> task {task_id}"), task_id))
}

/// Refuses when the wants list cannot be read: `next --claim` must not hand
/// out anything while it cannot tell whether a want goes first. A missing file
/// is a genuinely empty list.
pub fn ensure_readable(tasks_path: &Path) -> Result<(), String> {
    load(&wants_path(tasks_path)).map(|_| ())
}

/// What [`promote_for_claim`] found ahead of the p2 rows.
/// Ids of the in-scope wants that still await work (ready, captured or
/// specified). Never promotes.
pub fn open_ids(tasks_path: &Path, in_scope: impl Fn(&str) -> bool) -> Result<Vec<String>, String> {
    Ok(load(&wants_path(tasks_path))?
        .into_iter()
        .filter(|w| [STATUS_READY, STATUS_CAPTURED, STATUS_SPECIFIED].contains(&w.status.as_str()))
        .filter(|w| w.project.is_empty() || in_scope(&w.project))
        .map(|w| w.id)
        .collect())
}

pub enum WantStep {
    /// A ready want was promoted; this is its task id.
    Promoted(String),
    /// No ready want; this captured/specified one is to be advanced first.
    /// Nothing was written.
    ToAdvance { id: String, status: String },
    /// Observed that there is no captured, specified or ready want.
    Nothing,
}

/// The want step of `next --claim`, over the wants of the claim's project
/// (`in_scope`; an empty `project` always is): promote the first ready one,
/// else name the first captured/specified one.
pub fn promote_for_claim(
    tasks_path: &Path,
    in_scope: impl Fn(&str) -> bool,
) -> Result<WantStep, String> {
    let wants = load(&wants_path(tasks_path))?;
    let first = |statuses: &[&str]| {
        wants
            .iter()
            .filter(|w| statuses.contains(&w.status.as_str()))
            .filter(|w| w.project.is_empty() || in_scope(&w.project))
            .min_by_key(|w| (prio_rank(&w.priority), w.captured_at))
    };
    let Some(w) = first(&[STATUS_READY]) else {
        return Ok(match first(&[STATUS_CAPTURED, STATUS_SPECIFIED]) {
            Some(w) => WantStep::ToAdvance {
                id: w.id.clone(),
                status: w.status.clone(),
            },
            None => WantStep::Nothing,
        });
    };
    match promote_task(tasks_path, &w.id) {
        Ok((msg, task_id)) => {
            eprintln!("{msg} (commit tasks.toml and wants.toml)");
            Ok(WantStep::Promoted(task_id))
        }
        Err(code) => Err(format!(
            "promoting ready want {id} failed (exit {code}, reason above); while it stays \
             first, no lower-priority task is claimed. Fix it, or remove it with \
             `backlog want drop {id} --reason <why>`",
            id = w.id
        )),
    }
}

/// May a want be promoted now? True when `backlog next` is empty or p2.
fn next_allows_promote(project: &str) -> Result<bool, String> {
    let exe = std::env::current_exe().map_err(|e| format!("cannot locate backlog: {e}"))?;
    let out = std::process::Command::new(exe)
        .args(["next", "--project", project])
        .output()
        .map_err(|e| format!("cannot run backlog next: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "backlog next failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    if text == "no pending tasks" {
        return Ok(true);
    }
    let v: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("cannot parse backlog next: {e}"))?;
    let tags = v
        .get("tags")
        .and_then(|t| t.as_array())
        .ok_or("backlog next output has no tags")?;
    Ok(!tags
        .iter()
        .any(|t| matches!(t.as_str(), Some("p0") | Some("p1"))))
}

/// `want promote --next`: one ready want, only if `backlog next` is p2/empty.
pub fn promote_next(tasks_path: &Path) -> i32 {
    let wants = match load(&wants_path(tasks_path)) {
        Ok(w) => w,
        Err(why) => {
            eprintln!("want promote: {why}");
            return 2;
        }
    };
    let Some(w) = wants
        .iter()
        .filter(|w| w.status == STATUS_READY)
        .min_by_key(|w| (prio_rank(&w.priority), w.captured_at))
    else {
        println!("want promote: no ready want");
        return 0;
    };
    let project = if w.project.is_empty() {
        match std::env::current_dir() {
            Ok(c) => c.to_string_lossy().into_owned(),
            Err(e) => {
                eprintln!("want promote: no cwd ({e})");
                return 2;
            }
        }
    } else {
        w.project.clone()
    };
    match next_allows_promote(&project) {
        Ok(true) => promote(tasks_path, &w.id),
        Ok(false) => {
            println!("want promote: not promoting, backlog next is p0/p1");
            0
        }
        Err(why) => {
            eprintln!("want promote: cannot determine backlog next, not promoting ({why})");
            2
        }
    }
}
