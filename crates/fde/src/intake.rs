//! `fde intake --task <ID> --spec <SPEC> [TARGET]` and `fde intake done
//! [TARGET]` (docs/DESIGN-fde-stage3-flow-integration.md pieces 8 and 9).
//!
//! `intake` claims exactly the named backlog task for this session
//! (`backlog next --claim --id <ID>`; fde-t17 R3: a task that cannot be claimed
//! makes backlog exit 1 and nothing is claimed; a bare `next --claim`, which
//! hands out the queue head, is never run), registers the target exactly like `fde begin --spec`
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

pub(crate) mod writeback;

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
pub(crate) const SPEC_TYPES: [&str; 5] = ["existing", "new", "legacy", "web", "harness"];

/// `fde begin`'s type check (backlog S5, fail-open fix). A statement that
/// CONTAINS `type:` but is not the canonical form (the whole statement, trimmed,
/// is `type: <kind>`) is prose that `strip_prefix("type:")` cannot read, so the
/// smoke requirement would be silently dropped. `Some(reason)` = cannot
/// determine (the caller exits 2 and registers nothing): a non-canonical
/// statement, several canonical forms, or a kind outside `SPEC_TYPES`.
/// `None` = exactly one canonical known form, or no `type:` assumption at all.
/// (`fde intake` keeps its own stricter exit-1 check, `spec_type_check`.)
pub(crate) fn begin_type_refusal(assumptions: &[crate::delegate::Assumption]) -> Option<String> {
    let mut canonical: Vec<&str> = Vec::new();
    for a in assumptions {
        let st = a.statement.trim();
        if !st.contains("type:") {
            continue;
        }
        match st.strip_prefix("type:").map(str::trim) {
            Some(k) if !k.is_empty() && !k.contains(char::is_whitespace) => canonical.push(k),
            _ => {
                return Some(format!(
                    "an assumption mentions `type:` but is not the canonical form (the whole \
                     statement must be `type: <kind>`): {st:?}"
                ))
            }
        }
    }
    let allowed = SPEC_TYPES.join(" | ");
    match canonical.as_slice() {
        [] => None,
        [k] if SPEC_TYPES.contains(k) => None,
        [k] => Some(format!(
            "the spec's `type: {k}` is unknown (known: {allowed})"
        )),
        many => Some(format!(
            "the spec has {} `type:` assumptions ({}); declare exactly one",
            many.len(),
            many.join(", ")
        )),
    }
}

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
    /// Ran and exited exactly 1 (backlog's "refused" exit; reason). Callers
    /// that do not distinguish it treat it like [`Ran::Failed`].
    Exit1(String),
}

/// 02a0a3a8: where `backlog done` runs. The backlog store refuses writes from
/// a repo's PRIMARY working tree (it only receives merges), so when the intake
/// cwd is that primary tree and the target is a LINKED worktree of the SAME
/// repo (same git common dir), run in the target root instead. Every other
/// case — an external target in another repo (fde's main use), or anything git
/// cannot answer — keeps the intake cwd: that is the pre-fix behaviour, and in
/// the primary-tree case backlog itself then refuses (exit 2), so an
/// undetermined answer never turns into a write anywhere new.
fn store_write_dir(backlog_dir: &Path, target_root: &Path) -> PathBuf {
    let (Determination::Known(store), Determination::Known(tgt)) = (
        crate::git::common_dir(backlog_dir),
        crate::git::common_dir(target_root),
    ) else {
        return backlog_dir.to_path_buf();
    };
    let Determination::Known(top) = crate::git::show_toplevel(backlog_dir) else {
        return backlog_dir.to_path_buf();
    };
    // Primary tree: its `.git` is the common dir itself (a directory). In a
    // linked worktree `.git` is a file, so canonicalize differs or fails.
    let intake_is_primary = top.join(".git").canonicalize().ok().as_ref() == Some(&store);
    let target_is_linked = target_root.join(".git").is_file();
    if intake_is_primary && target_is_linked && store == tgt {
        target_root.to_path_buf()
    } else {
        backlog_dir.to_path_buf()
    }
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
        let why = format!(
            "`backlog {}` exited {}: {}",
            args.join(" "),
            out.status
                .code()
                .map_or_else(|| "by signal".to_owned(), |c| c.to_string()),
            String::from_utf8_lossy(&out.stderr).trim()
        );
        return if out.status.code() == Some(1) {
            Ran::Exit1(why)
        } else {
            Ran::Failed(why)
        };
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
        Ran::Failed(why) | Ran::Exit1(why) => Err(why),
    }
}

/// Longest a run waits for another intake on the same target.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(120);

/// Held per-target intake lock: an flock on `intake.lock` in the target's
/// state dir. Released on drop; the lock file (and the target dir, when it is
/// then empty) is removed while still holding the lock so a refused intake
/// leaves the state dir as it found it.
struct TargetLock {
    file: std::fs::File,
    path: PathBuf,
}

impl Drop for TargetLock {
    fn drop(&mut self) {
        // Best-effort cleanup of an empty marker; the lock itself is released
        // when `file` closes. Waiters re-verify the inode after locking, so an
        // unlink here can never let two holders in.
        let _ = std::fs::remove_file(&self.path);
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::remove_dir(dir);
        }
        let _ = &self.file;
    }
}

/// Take the exclusive per-target intake lock. The kernel drops an flock when
/// its holder dies, so a dead holder never needs reaping and a live one is
/// never stolen from. After locking, the path's inode must still be the one
/// locked (the previous holder unlinks on release); otherwise retry.
/// `Err(msg)` = could not take it (timeout or undeterminable): the caller
/// refuses with exit 2 and never proceeds without the lock.
fn lock_target(state_dir: &Path, state_key: &str) -> Result<TargetLock, String> {
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::io::AsRawFd;
    let dir = state::target_dir(state_dir, state_key);
    let path = dir.join("intake.lock");
    let start = std::time::Instant::now();
    loop {
        if start.elapsed() >= LOCK_WAIT {
            return Err(format!(
                "timed out after {}s waiting for {} (another intake holds it)",
                LOCK_WAIT.as_secs(),
                path.display()
            ));
        }
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let f = match std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
        {
            Ok(f) => f,
            // The dir was removed by a releasing holder between create and open.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("cannot open {}: {e}", path.display())),
        };
        // SAFETY: flock on a valid fd owned by `f`.
        let r = unsafe { libc::flock(f.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if r != 0 {
            let e = std::io::Error::last_os_error();
            match e.raw_os_error() {
                Some(c) if c == libc::EWOULDBLOCK || c == libc::EINTR => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                }
                _ => return Err(format!("cannot lock {}: {e}", path.display())),
            }
        }
        let fd_ino = f
            .metadata()
            .map_err(|e| format!("cannot stat the locked fd: {e}"))?
            .ino();
        match std::fs::metadata(&path) {
            Ok(m) if m.ino() == fd_ino => return Ok(TargetLock { file: f, path }),
            // Unlinked/replaced by the previous holder: we hold a dead inode.
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot stat {}: {e}", path.display())),
        }
    }
}

/// `fde intake`. Exit codes: 0 ok, 1 refused, 2 undetermined.
///
/// "Not registered -> claim -> register" runs under a per-target lock so
/// concurrent intakes on one target cannot both pass the registration check.
pub fn run(
    task: &str,
    spec: &Path,
    out_of_order: Option<&str>,
    target: &ResolvedTarget,
    state_dir: &Path,
) -> i32 {
    let _lock = match lock_target(state_dir, &target.state_key) {
        Ok(l) => l,
        Err(why) => {
            say(format!(
                "fde intake: refused: the per-target lock could not be taken ({why}); nothing was claimed or registered"
            ));
            return 2;
        }
    };
    run_locked(task, spec, out_of_order, target, state_dir)
}

fn run_locked(
    task: &str,
    spec: &Path,
    out_of_order: Option<&str>,
    target: &ResolvedTarget,
    state_dir: &Path,
) -> i32 {
    // fde-t17 R1: a primary work tree shared with linked worktrees is never a
    // target; refused before anything is claimed or registered.
    if let Some((code, msg)) = crate::delegate::shared_primary_refusal(&target.root) {
        say(format!("fde intake: {msg}"));
        return code;
    }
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
    let mut claim = vec!["next", "--claim", "--id", task];
    if let Some(reason) = out_of_order {
        claim.extend(["--out-of-order", reason]);
    }
    let claimed = match run_backlog(&dir, &claim) {
        Ran::Ok(s) => s,
        Ran::Exit1(why) => {
            say(format!(
                "fde intake: refused: task {task} could not be claimed (nothing was claimed or registered): {why}"
            ));
            return 1;
        }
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
    // fde-t9: decide and check the write-back targets BEFORE `backlog done`.
    let plan = match writeback::preflight(
        &link.tags,
        &link.tags_undetermined,
        &link.backlog_dir,
        target,
        state_dir,
    ) {
        Ok(p) => p,
        Err(why) => {
            say(format!(
                "fde intake done: refused before `backlog done` (it was NOT run): {why}"
            ));
            return 2;
        }
    };
    let done_dir = store_write_dir(&link.backlog_dir, &target.root);
    match run_backlog(
        &done_dir,
        &["done", &link.task, "--test", &cmd, "--red-rev", &rev],
    ) {
        Ran::Ok(out) => {
            say(format!(
                "fde intake done: backlog task {} marked done\n{}",
                link.task,
                out.trim_end()
            ));
            match plan.apply(&link.backlog_dir) {
                Ok(()) => 0,
                Err(report) => {
                    say(report);
                    2
                }
            }
        }
        Ran::Failed(why) | Ran::Exit1(why) => {
            say(format!("fde intake done: {why}"));
            2
        }
    }
}

/// fde-t17 R2: may `fde begin` replace the spec of a target that `fde intake`
/// linked? Only while the engagement has not started: the target is
/// unratified (`ratification.json` absent), the evidence ledger holds zero
/// records (absent file = 0; the raw count, past epochs included), and the
/// calling session is the one recorded in `intake.json`.
///
/// `Known(true)` = replace allowed; `Known(false)` = keep the refusal (exit 1);
/// `Undetermined` = an unreadable ledger / link (exit 2).
pub fn begin_may_replace(state_dir: &Path, state_key: &str) -> Determination<bool> {
    let dir = state::target_dir(state_dir, state_key);
    let link: Link = match state::read_json(&dir.join(LINK_FILE)) {
        Determination::Known(Some(l)) => l,
        Determination::Known(None) => {
            return Determination::undetermined("intake.json vanished while it was being read")
        }
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    match dir.join("ratification.json").try_exists() {
        Ok(true) => return Determination::known(false),
        Ok(false) => {}
        Err(e) => {
            return Determination::undetermined(format!("cannot stat ratification.json: {e}"))
        }
    }
    let records = match state::read_json::<serde_json::Value>(&dir.join("evidence.json")) {
        Determination::Known(None) => 0,
        Determination::Known(Some(v)) => match v.get("records").and_then(|r| r.as_array()) {
            Some(a) => a.len(),
            None => {
                return Determination::undetermined(
                    "evidence.json has no `records` array; its record count is unknown",
                )
            }
        },
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    if records > 0 {
        return Determination::known(false);
    }
    match owner::session_id() {
        Some(s) => Determination::known(s == link.session),
        None => Determination::known(false),
    }
}

/// fde-t17 R2: replace the registered spec through [`ratify::begin`] while
/// keeping `intake.json` (untouched by `begin`) and the owner: `begin` rewrites
/// owner.json to the calling session, so the previous bytes are put back when
/// they existed. A failed restore is `Undetermined` (the registration already
/// changed; the message says so).
pub fn replace_spec(target: &ResolvedTarget, spec: &Path, state_dir: &Path) -> Verdict {
    let owner_path = state::target_dir(state_dir, &target.state_key).join(owner::OWNER_FILE);
    let before = match std::fs::read(&owner_path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => {
            return Verdict::undetermined(format!(
                "cannot read {}: {e}; the spec was not replaced",
                owner_path.display()
            ))
        }
    };
    let v = ratify::begin(target, spec, state_dir);
    if let (Verdict::Clean(_), Some(bytes)) = (&v, before) {
        if let Determination::Undetermined(why) = state::write_bytes_atomic(&owner_path, &bytes) {
            return Verdict::undetermined(format!(
                "the spec was replaced but the previous owner.json could not be restored: {}",
                why.as_str()
            ));
        }
    }
    v
}
