//! `fde session-start`: the SessionStart hook (user ruling 2026-12-15 「ゴールまで
//! 止まらないというのは仕組みとしていれて」, AI judgment D1).
//!
//! `fde stop-gate`'s P-driver predicate only blocks a session that is a
//! registered backlog driver, and registering was a manual `backlog driver
//! register`. A session that never registered could idle while the backlog had
//! claimable work. This hook registers the session automatically:
//!
//! | repo state | action |
//! |---|---|
//! | `FDE_NO_AUTODRIVE=1` (set by the human) | nothing (the only opt-out) |
//! | no `<repo>/.backlog/tasks.toml` (stat says NotFound) | nothing |
//! | the store exists, **or cannot be stat'ed** | `backlog driver register --session-id S --project P` |
//!
//! "Cannot be determined" resolves to registering (restrictive: keep working).
//! A registration that fails (no session id, `backlog` not locatable, non-zero
//! exit, timeout) is never silent: the hook prints a `systemMessage` saying so.
//! The hook itself never blocks session start (SessionStart has no verdict);
//! the verdict is the Stop gate's, which this registration feeds.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use harness_core::boundary;
use harness_core::verdict::Determination;
use serde_json::{json, Value};

const REGISTER_TIMEOUT: Duration = Duration::from_secs(8);

/// What the hook decided for one SessionStart payload.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    /// Nothing to do (opted out, or no backlog store here).
    Skip,
    /// Register `session` as a driver of `project`. `note` is a visible
    /// message when the store could not be determined.
    Register {
        session: String,
        project: PathBuf,
        note: Option<String>,
    },
    /// Registration is wanted but impossible; say so.
    Unregistrable(String),
}

/// Pure decision. `opt_out`: the env var is exactly `1`.
pub fn decide(opt_out: bool, session: Option<&str>, project: &Path) -> Action {
    if opt_out {
        return Action::Skip;
    }
    let tasks = project.join(".backlog").join("tasks.toml");
    let note = match std::fs::metadata(&tasks) {
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Action::Skip,
        Err(e) => Some(format!(
            "backlog store {} could not be determined ({e}); registering anyway",
            tasks.display()
        )),
    };
    match session.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => Action::Register {
            session: s.to_owned(),
            project: project.to_path_buf(),
            note,
        },
        None => Action::Unregistrable(
            "the SessionStart payload has no session_id, so this session could not be \
             registered as a backlog driver (the Stop gate will not hold it to the backlog)"
                .to_owned(),
        ),
    }
}

fn register(session: &str, project: &Path) -> Result<(), String> {
    let exe = match harness_core::plugin_bin::resolve("backlog") {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => {
            return Err("`backlog` is neither in the plugin cache nor on $PATH".to_owned())
        }
        Determination::Undetermined(why) => {
            return Err(format!("cannot locate `backlog`: {}", why.as_str()))
        }
    };
    let mut cmd = Command::new(exe);
    cmd.args(["driver", "register", "--session-id", session, "--project"])
        .arg(project)
        .current_dir(project)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match boundary::run_with_timeout(&mut cmd, REGISTER_TIMEOUT) {
        Determination::Known(out) if out.code() == 0 => Ok(()),
        Determination::Known(out) => Err(format!(
            "`backlog driver register` exited {}: {}",
            out.code(),
            out.stderr().trim()
        )),
        Determination::Undetermined(why) => Err(format!(
            "`backlog driver register` could not be run: {}",
            why.as_str()
        )),
    }
}

/// Run the hook for a raw payload; returns the `systemMessage` to print, if any.
pub fn run_for(raw: &str) -> Option<String> {
    let payload: Option<Value> = serde_json::from_str(raw).ok();
    let session = crate::p_driver::session_of(
        payload
            .as_ref()
            .and_then(|v| v.get("session_id"))
            .and_then(Value::as_str),
    );
    let cwd = payload
        .as_ref()
        .and_then(|v| v.get("cwd"))
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())?;
    let project = match crate::git::show_toplevel(&cwd) {
        Determination::Known(p) => p,
        Determination::Undetermined(_) => cwd,
    };
    let opt_out = std::env::var("FDE_NO_AUTODRIVE").is_ok_and(|v| v == "1");
    match decide(opt_out, session.as_deref(), &project) {
        Action::Skip => None,
        Action::Unregistrable(m) => Some(format!("fde session-start: {m}")),
        Action::Register {
            session,
            project,
            note,
        } => match register(&session, &project) {
            Ok(()) => note.map(|n| format!("fde session-start: {n}")),
            Err(why) => Some(format!(
                "fde session-start: could NOT register this session as a backlog driver \
                 for {}: {why}{}",
                project.display(),
                note.map(|n| format!(" ({n})")).unwrap_or_default()
            )),
        },
    }
}

/// The SessionStart hook entry. Never returns.
pub fn run() -> ! {
    harness_core::hook::run_hook(|| {
        let raw = crate::stop_gate::read_raw().unwrap_or_default();
        if let Some(msg) = run_for(&raw) {
            println!("{}", json!({"systemMessage": msg}));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_out_skips_even_with_a_store() {
        assert_eq!(
            decide(true, Some("s"), Path::new("/nonexistent")),
            Action::Skip
        );
    }

    #[test]
    fn missing_store_skips() {
        let d = std::env::temp_dir().join("fde-ss-nostore-unit");
        assert_eq!(decide(false, Some("s"), &d), Action::Skip);
    }

    #[test]
    fn missing_session_is_visible_not_silent() {
        let d = std::env::temp_dir().join(format!("fde-ss-nosess-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".backlog")).unwrap();
        std::fs::write(d.join(".backlog/tasks.toml"), "").unwrap();
        assert!(matches!(decide(false, None, &d), Action::Unregistrable(_)));
        assert!(matches!(
            decide(false, Some("s"), &d),
            Action::Register { note: None, .. }
        ));
        let _ = std::fs::remove_dir_all(&d);
    }
}
