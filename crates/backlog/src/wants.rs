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

#[derive(Debug, Clone, Serialize, Deserialize)]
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
    }
}

/// `want add`. Returns the process exit code.
pub fn add(
    tasks_path: &Path,
    title: &str,
    notes: &str,
    priority: Option<&str>,
    project: &str,
    now: i64,
) -> i32 {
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
