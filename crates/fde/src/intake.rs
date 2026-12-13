//! `fde intake --task <ID> --spec <SPEC> [TARGET]` and `fde intake done
//! [TARGET]` (docs/DESIGN-fde-stage3-flow-integration.md pieces 8 and 9).
//!
//! `intake` claims the backlog task for this session (`backlog next --claim`;
//! the CLI has no claim-by-id, so a claim of a different task is released
//! again and refused), registers the target exactly like `fde begin --spec`
//! ([`crate::ratify::begin`]), and records the link in the target's state dir
//! (`intake.json`: task id, hashkey, session id, the directory `backlog` ran in).
//!
//! `intake done` acts only when `fde report` would exit 0 (the caller passes
//! that exit code in), then runs `backlog done <id> --test CMD --red-rev REV`
//! with a RED record of the current evidence epoch.
//!
//! Every `backlog` call is judged by its exit status first (CLAUDE.md 3): a
//! missing binary, a signal, a non-zero exit or unparseable output is exit 2
//! (undetermined), never "nothing to do".

use std::path::{Path, PathBuf};
use std::process::Command;

use harness_core::verdict::{Determination, Verdict};

use crate::target::ResolvedTarget;
use crate::{owner, ratify, state};

/// The link file in the target's state dir.
pub const LINK_FILE: &str = "intake.json";

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    schema: u32,
    task: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hashkey: Option<String>,
    session: String,
    /// The directory `backlog` ran in at intake; `intake done` runs there too.
    backlog_dir: PathBuf,
}

/// What a `backlog` run produced.
enum Ran {
    /// Exit 0, with stdout.
    Ok(String),
    /// Could not be run, or did not exit 0 (reason).
    Failed(String),
}

fn run_backlog(dir: &Path, args: &[&str]) -> Ran {
    let exe = match harness_core::plugin_bin::resolve("backlog") {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => {
            return Ran::Failed(
                "backlog not found (not in the plugin cache and not on $PATH)".to_owned(),
            )
        }
        Determination::Undetermined(why) => {
            return Ran::Failed(format!("cannot locate backlog: {}", why.as_str()))
        }
    };
    let out = match Command::new(&exe).args(args).current_dir(dir).output() {
        Ok(o) => o,
        Err(e) => return Ran::Failed(format!("cannot run {}: {e}", exe.display())),
    };
    if !out.status.success() {
        return Ran::Failed(format!(
            "`backlog {}` exited {}: {}",
            args.join(" "),
            out.status
                .code()
                .map_or_else(|| "by signal".to_owned(), |c| c.to_string()),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    match String::from_utf8(out.stdout) {
        Ok(s) => Ran::Ok(s),
        Err(_) => Ran::Failed(format!("`backlog {}` printed non-UTF-8", args.join(" "))),
    }
}

fn say(msg: impl std::fmt::Display) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{msg}");
}

fn unclaim(dir: &Path, id: &str) -> Result<(), String> {
    match run_backlog(dir, &["unclaim", id]) {
        Ran::Ok(_) => Ok(()),
        Ran::Failed(why) => Err(why),
    }
}

/// `fde intake`. Exit codes: 0 ok, 1 refused, 2 undetermined.
pub fn run(task: &str, spec: &Path, target: &ResolvedTarget, state_dir: &Path) -> i32 {
    let Some(session) = owner::session_id() else {
        say("fde intake: the calling session id (CLAUDE_CODE_SESSION_ID) is absent or blank; nothing was claimed or registered");
        return 2;
    };
    let dir = match std::env::current_dir() {
        Ok(d) => d,
        Err(e) => {
            say(format!(
                "fde intake: cannot read the current directory: {e}"
            ));
            return 2;
        }
    };
    // `fde begin` re-registers silently; intake must not take over a target
    // that already has a registration (and its owner), so refuse before any
    // claim is taken.
    if ratify::is_registered_key(state_dir, &target.state_key) {
        say(format!(
            "fde intake: refused: the target {} is already registered; nothing was claimed",
            target.root.display()
        ));
        return 1;
    }
    let claimed = match run_backlog(&dir, &["next", "--claim"]) {
        Ran::Ok(s) => s,
        Ran::Failed(why) => {
            say(format!("fde intake: {why}"));
            return 2;
        }
    };
    if claimed.trim() == "no pending tasks" {
        say(format!(
            "fde intake: refused: no pending tasks, so {task} cannot be claimed"
        ));
        return 1;
    }
    let json: serde_json::Value = match serde_json::from_str(&claimed) {
        Ok(v) => v,
        Err(e) => {
            say(format!(
                "fde intake: `backlog next --claim` output is not JSON: {e}"
            ));
            return 2;
        }
    };
    let Some(id) = json
        .get("id")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    else {
        say("fde intake: `backlog next --claim` output has no task id");
        return 2;
    };
    let hashkey = json
        .get("hashkey")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    if id != task {
        // A claim we did not ask for: release it, refuse.
        return match unclaim(&dir, id) {
            Ok(()) => {
                say(format!(
                    "fde intake: refused: the next pending task is {id}, not {task} (the task is not pending, or claimed by another session); released the claim on {id}"
                ));
                1
            }
            Err(why) => {
                say(format!(
                    "fde intake: refused: the next pending task is {id}, not {task}, and releasing the claim on {id} FAILED (claim left behind): {why}"
                ));
                2
            }
        };
    }
    let code = match ratify::begin(target, spec, state_dir) {
        Verdict::Clean(_) => 0,
        Verdict::Violation(why) => {
            say(why);
            1
        }
        Verdict::Undetermined(why) => {
            say(why);
            2
        }
    };
    if code != 0 {
        if let Err(why) = unclaim(&dir, task) {
            say(format!(
                "fde intake: registration failed AND releasing the claim on {task} failed (claim left behind): {why}"
            ));
            return 2;
        }
        return code;
    }
    let link = Link {
        schema: 1,
        task: task.to_owned(),
        hashkey,
        session,
        backlog_dir: dir.clone(),
    };
    let path = state::target_dir(state_dir, &target.state_key).join(LINK_FILE);
    if let Determination::Undetermined(why) = state::write_json_atomic(&path, &link) {
        let rel = unclaim(&dir, task);
        say(format!(
            "fde intake: the target IS registered but the task link could not be written: {}{}",
            why.as_str(),
            match rel {
                Ok(()) => format!("; released the claim on {task}"),
                Err(w) => format!("; releasing the claim on {task} FAILED too: {w}"),
            }
        ));
        return 2;
    }
    say(format!(
        "fde intake: task {task} claimed and the target registered; run `fde intake done` when `fde report` is 0"
    ));
    0
}

/// `fde intake done`. `report_exit` is the exit code `fde report` gave for the
/// target (already printed by the caller); only 0 lets this go on.
pub fn done(report_exit: i32, target: &ResolvedTarget, state_dir: &Path) -> i32 {
    let path = state::target_dir(state_dir, &target.state_key).join(LINK_FILE);
    let link: Link = match state::read_json(&path) {
        Determination::Known(Some(l)) => l,
        Determination::Known(None) => {
            say("fde intake done: refused: this target has no intake link (it was not registered with `fde intake`); backlog untouched");
            return 1;
        }
        Determination::Undetermined(why) => {
            say(format!(
                "fde intake done: the intake link is unreadable: {}",
                why.as_str()
            ));
            return 2;
        }
    };
    if report_exit != 0 {
        say(format!(
            "fde intake done: refused: `fde report` exited {report_exit} (not complete); backlog untouched"
        ));
        return 1;
    }
    let (cmd, rev) = match crate::evidence::red_witness(target, state_dir) {
        Determination::Known(x) => x,
        Determination::Undetermined(why) => {
            say(format!("fde intake done: {}", why.as_str()));
            return 2;
        }
    };
    match run_backlog(
        &link.backlog_dir,
        &["done", &link.task, "--test", &cmd, "--red-rev", &rev],
    ) {
        Ran::Ok(out) => {
            say(format!(
                "fde intake done: backlog task {} marked done\n{}",
                link.task,
                out.trim_end()
            ));
            0
        }
        Ran::Failed(why) => {
            say(format!("fde intake done: {why}"));
            2
        }
    }
}
