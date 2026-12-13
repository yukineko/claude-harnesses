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
    /// The claimed task's backlog tags (supply source: compass / scout /
    /// hyp:ID), only when the claim output carried a well-formed array of
    /// strings. Never written as an empty array for an unreadable value: see
    /// `tags_undetermined`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tags: Option<Vec<String>>,
    /// Why the tags could not be read (missing / not an array / non-string
    /// element). Exactly one of `tags` and `tags_undetermined` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tags_undetermined: Option<String>,
    session: String,
    /// The directory `backlog` ran in at intake; `intake done` runs there too.
    backlog_dir: PathBuf,
}

/// The claimed task's tags, or why they cannot be read. A missing field, a
/// non-array, or a non-string element is undetermined, never an empty set.
fn read_tags(json: &serde_json::Value) -> Result<Vec<String>, String> {
    let Some(v) = json.get("tags") else {
        return Err("the claim output has no `tags` field".to_owned());
    };
    let Some(arr) = v.as_array() else {
        return Err("the claim output's `tags` is not an array".to_owned());
    };
    let mut out = Vec::with_capacity(arr.len());
    for e in arr {
        match e.as_str() {
            Some(s) => out.push(s.to_owned()),
            None => {
                return Err("the claim output's `tags` has a non-string element".to_owned());
            }
        }
    }
    Ok(out)
}

/// The spec types `fde intake` accepts (design stage 4, D-7: recorded, not yet
/// acted on; the list is not frozen).
const SPEC_TYPES: [&str; 5] = ["existing", "new", "legacy", "web", "harness"];

/// Stage-4 piece 8: exactly one `[[assumption]]` whose statement starts with
/// `type:` must name a known type; `legacy` must be `blocking = true`.
/// `Err((exit, reason))`: 1 = the spec is wrong (refused), 2 = the spec could
/// not be read (undetermined). Every doubt resolves to a refusal.
fn spec_type_check(spec: &Path) -> Result<(), (i32, String)> {
    let bytes = std::fs::read(spec)
        .map_err(|e| (2, format!("cannot read the spec {}: {e}", spec.display())))?;
    let assumptions = match crate::delegate::read_assumptions(spec, &bytes) {
        Determination::Known(a) => a,
        Determination::Undetermined(why) => return Err((2, why.as_str().to_owned())),
    };
    let typed: Vec<_> = assumptions
        .iter()
        .filter_map(|a| {
            a.statement
                .trim_start()
                .strip_prefix("type:")
                .map(|v| (v.trim().to_owned(), a.blocking))
        })
        .collect();
    let allowed = SPEC_TYPES.join(" | ");
    match typed.as_slice() {
        [] => Err((
            1,
            format!(
                "the spec has no type assumption: add an `[[assumption]]` whose statement is `type: <{allowed}>`"
            ),
        )),
        [(ty, blocking)] => {
            if !SPEC_TYPES.contains(&ty.as_str()) {
                Err((
                    1,
                    format!("the spec's type `{ty}` is unknown (known: {allowed})"),
                ))
            } else if ty == "legacy" && !blocking {
                Err((
                    1,
                    "the spec's type `legacy` requires `blocking = true` on its assumption"
                        .to_owned(),
                ))
            } else {
                Ok(())
            }
        }
        _ => Err((
            1,
            "the spec has more than one type assumption; declare exactly one".to_owned(),
        )),
    }
}

/// What a `backlog` run produced.
enum Ran {
    /// Exit 0, with stdout.
    Ok(String),
    /// Could not be run, or did not exit 0 (reason).
    Failed(String),
}

fn run_backlog(dir: &Path, args: &[&str]) -> Ran {
    run_tool("backlog", dir, args)
}

/// Run a sibling harness binary (`backlog` / `hypothesis` / `compass`), judged
/// by exit status first; its stderr is carried verbatim into the failure.
fn run_tool(name: &str, dir: &Path, args: &[&str]) -> Ran {
    let exe = match harness_core::plugin_bin::resolve(name) {
        Determination::Known(Some(p)) => p,
        Determination::Known(None) => {
            return Ran::Failed(format!(
                "{name} not found (not in the plugin cache and not on $PATH)"
            ))
        }
        Determination::Undetermined(why) => {
            return Ran::Failed(format!("cannot locate {name}: {}", why.as_str()))
        }
    };
    let out = match Command::new(&exe).args(args).current_dir(dir).output() {
        Ok(o) => o,
        Err(e) => return Ran::Failed(format!("cannot run {}: {e}", exe.display())),
    };
    if !out.status.success() {
        return Ran::Failed(format!(
            "`{name} {}` exited {}: {}",
            args.join(" "),
            out.status
                .code()
                .map_or_else(|| "by signal".to_owned(), |c| c.to_string()),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    match String::from_utf8(out.stdout) {
        Ok(s) => Ran::Ok(s),
        Err(_) => Ran::Failed(format!("`{name} {}` printed non-UTF-8", args.join(" "))),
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
    // Stage-4 piece 8: the spec must declare a known type, checked BEFORE
    // anything is claimed.
    // Only a spec that was read and found wrong is refused here (exit 1). A spec
    // that cannot be read at all (code 2) falls through: `ratify::begin` reads
    // the same bytes with the same parser, refuses, and the claim is released
    // (pinned by `begin_failing_after_claim_releases_the_claim`).
    if let Err((1, why)) = spec_type_check(spec) {
        say(format!("fde intake: refused: {why}; nothing was claimed"));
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
    let (tags, tags_undetermined) = match read_tags(&json) {
        Ok(t) => (Some(t), None),
        Err(why) => (None, Some(format!("undetermined: {why}"))),
    };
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
        tags,
        tags_undetermined,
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
        }
        Ran::Failed(why) => {
            say(format!("fde intake done: {why}"));
            return 2;
        }
    }
    source_sinks(&link, target, state_dir)
}

/// After `backlog done` succeeded: act on the supply-source tags (stage 4
/// pieces 4 and 5). Build != validate: a `hyp:<id>` tag only moves the
/// hypothesis to awaiting-measurement; `compass` records an outcome from fde's
/// observed facts. Unreadable tags are reported as undetermined (exit 0: the stage-3 tests pin it; no sink runs); any failing sink is exit 2 (the backlog
/// task is already done and the message says so).
fn source_sinks(link: &Link, target: &ResolvedTarget, state_dir: &Path) -> i32 {
    let tags = match &link.tags {
        Some(t) => t,
        None => {
            say(format!(
                "fde intake done: the task tags are undetermined ({}); no hypothesis/compass sink was run (stage-3 links carry no tags; exit stays 0). Backlog task {} is already done.",
                link.tags_undetermined.as_deref().unwrap_or("not recorded"),
                link.task
            ));
            return 0;
        }
    };
    for tag in tags {
        let Some(id) = tag.strip_prefix("hyp:") else {
            continue;
        };
        if id.trim().is_empty() {
            say(format!(
                "fde intake done: tag {tag:?} names no hypothesis id; backlog task {} is already done",
                link.task
            ));
            return 2;
        }
        match run_tool("hypothesis", &link.backlog_dir, &["await-measurement", id]) {
            Ran::Ok(out) => say(format!(
                "fde intake done: hypothesis {id} awaiting-measurement (not validated)\n{}",
                out.trim_end()
            )),
            Ran::Failed(why) => {
                say(format!(
                    "fde intake done: {why}\n(backlog task {} was already marked done)",
                    link.task
                ));
                return 2;
            }
        }
    }
    if tags.iter().any(|t| t == "compass") {
        return compass_outcome(link, target, state_dir);
    }
    0
}

/// `compass suggest-verdict` then `compass outcome` from the GREEN
/// requirements of the current evidence epoch. The verdict is the compass
/// suggestion verbatim; an unreadable or unknown one is never guessed.
fn compass_outcome(link: &Link, target: &ResolvedTarget, state_dir: &Path) -> i32 {
    let done_note = format!("(backlog task {} was already marked done)", link.task);
    let greens = match crate::evidence::green_witnesses(target, state_dir) {
        Determination::Known(g) => g,
        Determination::Undetermined(why) => {
            say(format!("fde intake done: {} {done_note}", why.as_str()));
            return 2;
        }
    };
    let delta = greens.len().to_string();
    let suggested = match run_tool(
        "compass",
        &link.backlog_dir,
        &[
            "suggest-verdict",
            "--tests-delta",
            &delta,
            "--regressions",
            "0",
        ],
    ) {
        Ran::Ok(out) => out,
        Ran::Failed(why) => {
            say(format!("fde intake done: {why}\n{done_note}"));
            return 2;
        }
    };
    let verdict = match serde_json::from_str::<serde_json::Value>(suggested.trim())
        .ok()
        .and_then(|v| {
            v.get("suggested")
                .and_then(|s| s.as_str().map(str::to_owned))
        }) {
        Some(v) if ["forward", "unchanged", "backward"].contains(&v.as_str()) => v,
        _ => {
            say(format!(
                "fde intake done: `compass suggest-verdict` gave no known verdict: {:?}; outcome not recorded {done_note}",
                suggested.trim()
            ));
            return 2;
        }
    };
    let evidence: Vec<String> = greens
        .iter()
        .map(|(req, cmd)| format!("{req}: GREEN via `{cmd}`"))
        .collect();
    let mut args: Vec<&str> = vec!["outcome", "--verdict", &verdict];
    for ev in &evidence {
        args.push("--evidence");
        args.push(ev);
    }
    match run_tool("compass", &link.backlog_dir, &args) {
        Ran::Ok(out) => {
            say(format!(
                "fde intake done: compass outcome {verdict} recorded\n{}",
                out.trim_end()
            ));
            0
        }
        Ran::Failed(why) => {
            say(format!("fde intake done: {why}\n{done_note}"));
            2
        }
    }
}
