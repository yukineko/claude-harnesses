//! Master drain (ruling 2026-12-13: a member queues its merge into main;
//! merges in its own worktree branch stay allowed). The master processes the pending queue itself:
//!
//! * `push` items are COALESCED into ONE `git push origin <main>`, run only
//!   when the main tree is clean (no tracked change, no MERGE_HEAD /
//!   CHERRY_PICK_HEAD / REVERT_HEAD / rebase) and on a main branch. Dirty or
//!   mid-merge: nothing is pushed and the items stay `pending` (deferred, not
//!   failed). main == origin/main: zero pushes, items complete as "nothing to
//!   push". Any state that cannot be determined: no push (exit 2 / message).
//! * `rollout` items are COALESCED into ONE run of `SESSION_MASTER_ROLLOUT_CMD`
//!   (default `scripts/rollout-plugins.sh`, cwd = main tree), under the same
//!   clean-tree precondition, guarded by `rollout.lock` so two drains never
//!   roll out concurrently. Each request's flags are passed through, limited to
//!   an allowlist: `--plugin <name>` (repeatable), `--canary`, `--dry-run`.
//!   A request with no flags runs with `--canary`. An unknown flag or a
//!   non-rollout command fails that item with a reason and the script is not
//!   run for it (no fallback to the default). Coalescing: plugins are unioned
//!   (a request without `--plugin` means all), `--canary` if any asked,
//!   `--dry-run` only if every request asked.
//!
//! The CLI `drain` runs both synchronously. The hook (`hook drain`) never
//! waits: the push runs in a detached `drain --push-only` (own process group,
//! holds `drain.lock`, 30 min cap) and a pending rollout in a detached
//! `drain --rollout-only`. A failed background push leaves the requests
//! `pending` with the failure recorded in `result` and a `push-backoff.json`
//! (failed HEAD + `failed_at`) written in the group dir; the hook does not
//! spawn another push while HEAD is unchanged and
//! `SESSION_MASTER_PUSH_RETRY_SECS` (default 1800, clamped [60, 86400]) has not
//! elapsed (reply `push.backoff`). An unreadable record or HEAD means no spawn.
//! "nothing to push" is concluded only after a fresh `git fetch origin <branch>`
//! succeeded; a fetch failure is a push failure (undetermined), and a backoff
//! record that cannot be written is recorded on the items and returned as Err.
//! The CLI `drain` ignores the backoff; a successful push clears it.
//! Every completed item carries `outcome` / `result` so the requester sees it
//! (`results`, prompt hook).

use crate::config;
use crate::queue::Reply;
use crate::state;
use serde_json::{json, Value};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Detached background push (the real pre-push takes minutes): generous cap,
/// the process group is killed only here.
const PUSH_TIMEOUT_BG: Duration = Duration::from_secs(1800);
const PUSH_TIMEOUT_CLI: Duration = Duration::from_secs(300);
const ROLLOUT_TIMEOUT: Duration = Duration::from_secs(1800);
/// The hook timeout is 60s; the wait for the detached push must stay below it.
const PUSH_BUDGET_MAX_MS: u64 = 50_000;
const BACKOFF_FILE: &str = "push-backoff.json";
const DEFAULT_ROLLOUT: &str = "scripts/rollout-plugins.sh";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// CLI: push and rollout, both synchronous.
    Full,
    /// Hook: push and rollout both detached; the hook returns at once.
    Hook,
    /// Background child: push only (holds `drain.lock` for the whole push).
    PushOnly,
    /// Background child: rollout only.
    RolloutOnly,
}

enum Phase1 {
    NotMaster(String),
    Master {
        push: Vec<String>,
        rollout: Vec<(String, String)>,
        group_key: String,
        common_dir: String,
    },
}

struct RunOut {
    ok: bool,
    timed_out: bool,
    text: String,
}

fn git_out(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("git {args:?} を起動できない ({e})"))?;
    if !o.status.success() {
        return Err(format!(
            "git {args:?} が失敗 ({}): {}",
            o.status,
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
}

enum Tree {
    Clean(String),
    Deferred(String),
}

fn tree_state(main: &Path) -> Result<Tree, String> {
    let git_dir = PathBuf::from(git_out(main, &["rev-parse", "--absolute-git-dir"])?);
    for f in [
        "MERGE_HEAD",
        "CHERRY_PICK_HEAD",
        "REVERT_HEAD",
        "rebase-merge",
        "rebase-apply",
    ] {
        let p = git_dir.join(f);
        match p.try_exists() {
            Ok(false) => {}
            Ok(true) => return Ok(Tree::Deferred(format!("{f} がある（統合の途中）"))),
            Err(e) => return Err(format!("{} の有無を判定できない ({e})", p.display())),
        }
    }
    let branch = match git_out(main, &["symbolic-ref", "--short", "-q", "HEAD"]) {
        Ok(b) if !b.is_empty() => b,
        _ => {
            return Ok(Tree::Deferred(
                "main tree が branch 上にない（detached）".into(),
            ))
        }
    };
    if !config::main_branches().contains(&branch) {
        return Ok(Tree::Deferred(format!(
            "main tree の branch が {branch}（main 系でない）"
        )));
    }
    let st = git_out(main, &["status", "--porcelain", "--untracked-files=no"])?;
    if !st.is_empty() {
        return Ok(Tree::Deferred("main tree に未 commit の変更がある".into()));
    }
    Ok(Tree::Clean(branch))
}

fn main_tree(common_dir: &str) -> Result<PathBuf, String> {
    let p = Path::new(common_dir);
    match (p.file_name().and_then(|n| n.to_str()), p.parent()) {
        (Some(".git"), Some(parent)) => Ok(parent.to_path_buf()),
        _ => Err(format!(
            "common dir {common_dir} から main tree を決められない"
        )),
    }
}

fn tail(s: &str) -> String {
    let t = s.trim();
    let n = t.chars().count();
    if n <= 600 {
        t.to_string()
    } else {
        t.chars().skip(n - 600).collect()
    }
}

fn run_bounded(mut c: Command, limit: Duration) -> Result<RunOut, String> {
    c.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = c.spawn().map_err(|e| format!("起動できない ({e})"))?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    for stream in [
        child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let mut s = stream;
            let mut buf = Vec::new();
            let _ = s.read_to_end(&mut buf);
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
    }
    drop(tx);
    let deadline = Instant::now() + limit;
    let (ok, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(st)) => break (st.success(), false),
            Ok(None) => {
                if Instant::now() >= deadline {
                    // SAFETY: signalling the process group we created.
                    unsafe {
                        libc::kill(-(child.id() as i32), libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    break (false, true);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("待てない ({e})")),
        }
    };
    let mut text = String::new();
    while let Ok(part) = rx.recv_timeout(Duration::from_secs(2)) {
        text.push_str(&part);
    }
    Ok(RunOut {
        ok,
        timed_out,
        text,
    })
}

fn complete(cwd: &Path, ids: &[String], outcome: &str, result: &str) -> Result<(), String> {
    let status = if outcome == "ok" { "done" } else { "failed" };
    state::with_state(cwd, |st, ctx| {
        for i in st
            .queue
            .iter_mut()
            .filter(|i| i.status == "pending" && ids.contains(&i.id))
        {
            i.status = status.to_string();
            i.completed_at = Some(ctx.now);
            i.outcome = Some(outcome.to_string());
            i.result = Some(result.to_string());
        }
    })
}

/// Background push failed: the requests stay `pending`; the failure is
/// recorded in `result` so the requester sees it.
fn record_failure(cwd: &Path, ids: &[String], why: &str) -> Result<(), String> {
    state::with_state(cwd, |st, _ctx| {
        for i in st
            .queue
            .iter_mut()
            .filter(|i| i.status == "pending" && ids.contains(&i.id))
        {
            i.result = Some(why.to_string());
        }
    })
}

/// Push phase. Returns a JSON fragment describing what happened.
fn push_phase(
    cwd: &Path,
    group_key: &str,
    main: &Path,
    ids: &[String],
    limit: Duration,
    keep_pending: bool,
) -> Result<Value, String> {
    if ids.is_empty() {
        return Ok(json!({"items": 0}));
    }
    let tree = match tree_state(main) {
        Ok(t) => t,
        Err(e) => {
            let why = format!("push 前の tree_state が失敗（判定不能。push していない）: {e}");
            return fail_push(cwd, group_key, ids, &why, keep_pending, "");
        }
    };
    let branch = match tree {
        Tree::Clean(b) => b,
        Tree::Deferred(why) => {
            return Ok(json!({"items": ids.len(), "pushed": false, "deferred": why}))
        }
    };
    let head = match git_out(main, &["rev-parse", "HEAD"]) {
        Ok(h) => h,
        Err(e) => {
            let why = format!("push 前の rev-parse HEAD が失敗（判定不能。push していない）: {e}");
            return fail_push(cwd, group_key, ids, &why, keep_pending, "");
        }
    };
    let remote = match git_out(main, &["rev-parse", &format!("origin/{branch}")]) {
        Ok(r) => r,
        Err(e) => {
            let why = format!(
                "push 前の rev-parse origin/{branch} が失敗（判定不能。push していない）: {e}"
            );
            return fail_push(cwd, group_key, ids, &why, keep_pending, &head);
        }
    };
    let remote = if head == remote {
        // "nothing to push" may only be concluded from a FRESH remote ref: a
        // failed fetch is undetermined (never "nothing to push").
        let spec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        if let Err(e) = git_out(main, &["fetch", "-q", "origin", &spec]) {
            let why = format!(
                "push 前の git fetch origin {branch} が失敗（判定不能。push していない）: {e}"
            );
            return fail_push(cwd, group_key, ids, &why, keep_pending, &head);
        }
        match git_out(main, &["rev-parse", &format!("origin/{branch}")]) {
            Ok(r) => r,
            Err(e) => {
                let why = format!(
                    "push 前の rev-parse origin/{branch} が失敗（判定不能。push していない）: {e}"
                );
                return fail_push(cwd, group_key, ids, &why, keep_pending, &head);
            }
        }
    } else {
        remote
    };
    if head == remote {
        let note = clear_note(group_key);
        complete(
            cwd,
            ids,
            "ok",
            &format!("nothing to push (main == origin/main){note}"),
        )?;
        return Ok(json!({"items": ids.len(), "pushed": false, "nothing_to_push": true}));
    }
    let mut c = Command::new("git");
    c.args(["push", "origin", &branch])
        .current_dir(main)
        .env("GIT_TERMINAL_PROMPT", "0");
    let out = run_bounded(c, limit)?;
    if out.ok {
        // The push landed: complete first; a clear failure is surfaced in the
        // result, never allowed to abort before the completion is recorded.
        let note = clear_note(group_key);
        complete(
            cwd,
            ids,
            "ok",
            &format!(
                "pushed origin {branch} ({} requests coalesced){note}",
                ids.len()
            ),
        )?;
        Ok(json!({"items": ids.len(), "pushed": true}))
    } else {
        let why = if out.timed_out {
            format!(
                "git push が timeout した（{}s。結果は判定不能）",
                limit.as_secs()
            )
        } else {
            format!("git push が失敗: {}", tail(&out.text))
        };
        fail_push(cwd, group_key, ids, &why, keep_pending, &head)
    }
}

/// A push attempt failed (or could not be attempted): record the reason on
/// the items and write the backoff record (failed HEAD + failed_at).
fn fail_push(
    cwd: &Path,
    group_key: &str,
    ids: &[String],
    why: &str,
    keep_pending: bool,
    head: &str,
) -> Result<Value, String> {
    if keep_pending {
        record_failure(cwd, ids, why)?;
    } else {
        complete(cwd, ids, "failed", why)?;
    }
    if let Err(e) = write_backoff(group_key, head, "") {
        // Retry once under a distinct tmp name; if that fails too, surface it
        // on the (still pending) items, where the master reads it, and fail.
        if let Err(e2) = write_backoff(group_key, head, "b") {
            let msg = format!("{why} / backoff record を書けない（再 push の抑止なし）: {e}; {e2}");
            record_failure(cwd, ids, &msg)?;
            return Err(msg);
        }
    }
    Ok(json!({"items": ids.len(), "pushed": false, "failed": why}))
}

/// Backoff record: `{"head": <sha or "" when unknown>, "failed_at": <unix s>}`
/// in the group dir. Missing = no backoff.
fn backoff_path(group_key: &str) -> Result<PathBuf, String> {
    state::lock_path(group_key, BACKOFF_FILE)
}

fn write_backoff(group_key: &str, head: &str, tag: &str) -> Result<(), String> {
    let p = backoff_path(group_key)?;
    let rec = json!({"head": head, "failed_at": config::now()?});
    let tmp = p.with_extension(format!("tmp{}{tag}", std::process::id()));
    std::fs::write(&tmp, rec.to_string())
        .map_err(|e| format!("backoff record を書けない ({}: {e})", tmp.display()))?;
    std::fs::rename(&tmp, &p)
        .map_err(|e| format!("backoff record を置けない ({}: {e})", p.display()))
}

fn clear_backoff(group_key: &str) -> Result<(), String> {
    let p = backoff_path(group_key)?;
    match std::fs::remove_file(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("backoff record を消せない ({}: {e})", p.display())),
    }
}

/// Clear the backoff after a success; a failure becomes a note appended to the
/// item result (the completion itself must not be lost).
fn clear_note(group_key: &str) -> String {
    match clear_backoff(group_key) {
        Ok(()) => String::new(),
        Err(e) => format!(" [warning: backoff を消せなかった: {e}]"),
    }
}

/// `Ok(None)`: push allowed. `Ok(Some(reason))`: back off (HEAD unchanged and
/// inside the window, or the state cannot be determined: restrictive).
fn backoff_reason(group_key: &str, main: &Path) -> Result<Option<String>, String> {
    let p = backoff_path(group_key)?;
    let raw = match std::fs::read_to_string(&p) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Ok(Some(format!(
                "判定不能: backoff record を読めない ({}: {e})。push は起動しない",
                p.display()
            )))
        }
    };
    let rec: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return Ok(Some(format!(
                "判定不能: backoff record が壊れている ({}: {e})。push は起動しない",
                p.display()
            )))
        }
    };
    let (Some(failed_head), Some(failed_at)) = (rec["head"].as_str(), rec["failed_at"].as_i64())
    else {
        return Ok(Some(format!(
            "判定不能: backoff record の形式が不正 ({})。push は起動しない",
            p.display()
        )));
    };
    let head = match git_out(main, &["rev-parse", "HEAD"]) {
        Ok(h) => h,
        Err(e) => {
            return Ok(Some(format!(
                "判定不能: main の HEAD を取れない ({e})。push は起動しない"
            )))
        }
    };
    if !failed_head.is_empty() && failed_head != head {
        return Ok(None);
    }
    let window = config::push_retry_secs();
    let elapsed = config::now()? - failed_at;
    if elapsed >= window {
        return Ok(None);
    }
    Ok(Some(format!(
        "前回の push が失敗（{elapsed}s 前、HEAD 同一）。{window}s 経つか main に新しい commit が入るまで再試行しない"
    )))
}

/// One parsed rollout request (allowlisted flags only).
struct RolloutReq {
    /// `None` = no `--plugin` (all plugins).
    plugins: Option<Vec<String>>,
    canary: bool,
    dry_run: bool,
}

/// Parse a queued rollout command. Allowlist: `--plugin <name>` (repeatable),
/// `--canary`, `--dry-run`. No flags -> `--canary`. Anything else is an error.
fn parse_rollout(cmd: &str) -> Result<RolloutReq, String> {
    let mut it = cmd.split_whitespace();
    let mut head = it.next().unwrap_or("");
    if head == "bash" || head == "sh" {
        head = it.next().unwrap_or("");
    }
    if Path::new(head).file_name().and_then(|n| n.to_str()) != Some("rollout-plugins.sh") {
        return Err(format!(
            "rollout ではないコマンドは実行しない（rollout-plugins.sh のみ）: {cmd}"
        ));
    }
    let mut plugins: Vec<String> = Vec::new();
    let (mut canary, mut dry_run, mut any) = (false, false, false);
    while let Some(t) = it.next() {
        any = true;
        match t {
            "--canary" => canary = true,
            "--dry-run" => dry_run = true,
            "--plugin" => match it.next() {
                Some(n) if !n.starts_with('-') => plugins.push(n.to_string()),
                _ => return Err(format!("--plugin に名前が無い: {cmd}")),
            },
            other => {
                return Err(format!(
                    "許可されていない rollout フラグ（--plugin/--canary/--dry-run のみ）: {other}"
                ))
            }
        }
    }
    if !any {
        canary = true;
    }
    Ok(RolloutReq {
        plugins: if plugins.is_empty() {
            None
        } else {
            Some(plugins)
        },
        canary,
        dry_run,
    })
}

/// Coalesce requests into one argv: plugins are unioned (any request without
/// `--plugin` means all plugins); `--canary` if any asked; `--dry-run` only if
/// every request asked (a real request must not be completed by a dry run).
fn merge_reqs(reqs: &[RolloutReq]) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    if !reqs.iter().any(|r| r.plugins.is_none()) {
        let mut seen: Vec<&String> = Vec::new();
        for r in reqs {
            for p in r.plugins.iter().flatten() {
                if !seen.contains(&p) {
                    seen.push(p);
                    args.push("--plugin".to_string());
                    args.push(p.clone());
                }
            }
        }
    }
    if reqs.iter().any(|r| r.canary) {
        args.push("--canary".to_string());
    }
    if reqs.iter().all(|r| r.dry_run) {
        args.push("--dry-run".to_string());
    }
    args
}

fn rollout_command(main: &Path, args: &[String]) -> Command {
    let cmd = match std::env::var("SESSION_MASTER_ROLLOUT_CMD") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => DEFAULT_ROLLOUT.to_string(),
    };
    let p = Path::new(&cmd);
    let full = if p.is_absolute() {
        p.to_path_buf()
    } else {
        main.join(p)
    };
    let mut c = Command::new(full);
    c.args(args).current_dir(main);
    c
}

/// `Some(master label)` when `session` is no longer master, read fresh from
/// state. Called while holding drain.lock / rollout.lock, so a takeover that
/// landed after drain's phase-1 check is seen before anything runs. No
/// election here: the stored role decides. Unreadable state is an error
/// (nothing runs).
fn not_master_now(session: &str, cwd: &Path) -> Result<Option<String>, String> {
    state::with_state(cwd, |st, _ctx| {
        if st.is_master(session) {
            None
        } else {
            Some(st.master_label())
        }
    })
}

fn rollout_phase(
    session: &str,
    cwd: &Path,
    group_key: &str,
    main: &Path,
    items: &[(String, String)],
) -> Result<Value, String> {
    if items.is_empty() {
        return Ok(json!({"items": 0}));
    }
    let lock_file = state::lock_path(group_key, "rollout.lock")?;
    let Some(_lock) = state::try_lock(&lock_file)? else {
        return Ok(
            json!({"items": items.len(), "ran": false, "deferred": "別の rollout が実行中"}),
        );
    };
    if let Some(m) = not_master_now(session, cwd)? {
        return Ok(json!({"items": items.len(), "ran": false, "not_master": m}));
    }
    // Unparsable / non-allowlisted requests fail with a reason; the script is
    // never run for them and there is no fallback to the default rollout.
    let mut ids: Vec<String> = Vec::new();
    let mut reqs: Vec<RolloutReq> = Vec::new();
    for (id, cmd) in items {
        match parse_rollout(cmd) {
            Ok(r) => {
                ids.push(id.clone());
                reqs.push(r);
            }
            Err(why) => complete(cwd, std::slice::from_ref(id), "failed", &why)?,
        }
    }
    if ids.is_empty() {
        return Ok(json!({"items": items.len(), "ran": false, "failed": "不正な rollout 要求"}));
    }
    let ids = &ids[..];
    if let Tree::Deferred(why) = tree_state(main)? {
        return Ok(json!({"items": ids.len(), "ran": false, "deferred": why}));
    }
    match run_bounded(rollout_command(main, &merge_reqs(&reqs)), ROLLOUT_TIMEOUT) {
        Ok(out) if out.ok => {
            complete(cwd, ids, "ok", "rollout ok")?;
            Ok(json!({"items": ids.len(), "ran": true}))
        }
        Ok(out) => {
            let why = if out.timed_out {
                "rollout が timeout した".to_string()
            } else {
                format!("rollout が失敗: {}", tail(&out.text))
            };
            complete(cwd, ids, "failed", &why)?;
            Ok(json!({"items": ids.len(), "ran": true, "failed": why}))
        }
        Err(e) => {
            let why = format!("rollout を起動できない: {e}");
            complete(cwd, ids, "failed", &why)?;
            Ok(json!({"items": ids.len(), "ran": false, "failed": why}))
        }
    }
}

/// Hook wall-clock budget for the push (`SESSION_MASTER_PUSH_BUDGET_MS`
/// overrides; an unparsable value falls back to the default).
fn push_budget() -> Duration {
    std::env::var("SESSION_MASTER_PUSH_BUDGET_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|ms| Duration::from_millis(ms.min(PUSH_BUDGET_MAX_MS)))
        .unwrap_or(Duration::from_secs(25))
}

/// Spawn `drain --push-only` detached (own process group, no stdio).
fn spawn_push(session: &str, cwd: &Path) -> Result<std::process::Child, String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("自分の実行ファイルを特定できない ({e})"))?;
    Command::new(exe)
        .args(["drain", "--push-only", "--session", session, "--cwd"])
        .arg(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("push の background 起動に失敗 ({e})"))
}

/// Spawn `drain --rollout-only` detached (own process group, no stdio).
fn spawn_rollout(session: &str, cwd: &Path) -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("自分の実行ファイルを特定できない ({e})"))?;
    Command::new(exe)
        .args(["drain", "--rollout-only", "--session", session, "--cwd"])
        .arg(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("rollout の background 起動に失敗 ({e})"))
}

pub fn drain(session: &str, cwd: &Path, mode: Mode) -> Result<Reply, String> {
    let p1 = state::with_state(cwd, |st, ctx| {
        if mode == Mode::Hook {
            st.touch(session, &cwd.display().to_string(), ctx.now);
        }
        st.elect(ctx.now, ctx.ttl);
        if !st.is_master(session) {
            return Phase1::NotMaster(st.master_label());
        }
        let ids = |kind: &str| -> Vec<String> {
            st.queue
                .iter()
                .filter(|i| i.status == "pending" && i.kind == kind)
                .map(|i| i.id.clone())
                .collect()
        };
        let rollout = st
            .queue
            .iter()
            .filter(|i| i.status == "pending" && i.kind == "rollout")
            .map(|i| (i.id.clone(), i.command.clone()))
            .collect();
        Phase1::Master {
            push: ids("push"),
            rollout,
            group_key: ctx.group.key.clone(),
            common_dir: ctx.group.common_dir.clone(),
        }
    })?;
    let (push, rollout, group_key, common_dir) = match p1 {
        Phase1::NotMaster(m) => {
            return Ok(Reply::refuse(
                1,
                format!(
                "session-master drain: {session} は member（master は {m}）。drain は master だけ"
            ),
            ))
        }
        Phase1::Master {
            push,
            rollout,
            group_key,
            common_dir,
        } => (push, rollout, group_key, common_dir),
    };
    let push = if mode == Mode::RolloutOnly {
        Vec::new()
    } else {
        push
    };
    let rollout = if mode == Mode::PushOnly {
        Vec::new()
    } else {
        rollout
    };
    if push.is_empty() && rollout.is_empty() {
        return Ok(Reply::ok(
            json!({"push": {"items": 0}, "rollout": {"items": 0}}),
        ));
    }
    let main = main_tree(&common_dir)?;
    let mut push_res = json!({"items": 0});
    if !push.is_empty() {
        let lock_file = state::lock_path(&group_key, "drain.lock")?;
        match state::try_lock(&lock_file)? {
            None => push_res = json!({"items": push.len(), "busy": true}),
            Some(lock) => {
                let backoff = if mode == Mode::Hook {
                    backoff_reason(&group_key, &main)?
                } else {
                    None
                };
                if let Some(why) = backoff {
                    push_res = json!({"items": push.len(), "backoff": why});
                } else if mode == Mode::Hook {
                    // Release before spawning: the child takes the lock itself.
                    drop(lock);
                    let mut child = spawn_push(session, cwd)?;
                    // Wait for the push only up to the hook budget; a slow
                    // pre-push keeps running detached after the hook returns.
                    let end = Instant::now() + push_budget();
                    let mut finished = false;
                    while Instant::now() < end {
                        match child.try_wait() {
                            Ok(Some(_)) => {
                                finished = true;
                                break;
                            }
                            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                            Err(_) => break,
                        }
                    }
                    push_res = json!({"items": push.len(), "background": !finished});
                } else {
                    let bg = mode == Mode::PushOnly;
                    let limit = if bg {
                        PUSH_TIMEOUT_BG
                    } else {
                        PUSH_TIMEOUT_CLI
                    };
                    // Re-check under the lock: a takeover between the phase-1
                    // check and this lock demoted us (sm-takeover follow-up).
                    push_res = match not_master_now(session, cwd)? {
                        Some(m) => json!({"items": push.len(), "ran": false, "not_master": m}),
                        None => push_phase(cwd, &group_key, &main, &push, limit, bg)?,
                    };
                }
            }
        }
    }
    let rollout_res = if rollout.is_empty() {
        json!({"items": 0})
    } else if mode == Mode::Hook {
        // Cheap pre-checks so a deferred rollout does not spawn a child on
        // every hook call; the child re-checks both under its own lock.
        match tree_state(&main)? {
            Tree::Deferred(why) => json!({"items": rollout.len(), "deferred": why}),
            Tree::Clean(_) => {
                let lock_file = state::lock_path(&group_key, "rollout.lock")?;
                if state::try_lock(&lock_file)?.is_none() {
                    json!({"items": rollout.len(), "deferred": "別の rollout が実行中"})
                } else {
                    spawn_rollout(session, cwd)?;
                    json!({"items": rollout.len(), "background": true})
                }
            }
        }
    } else {
        rollout_phase(session, cwd, &group_key, &main, &rollout)?
    };
    Ok(Reply::ok(json!({"push": push_res, "rollout": rollout_res})))
}

/// Hook body: the stdout line (a `systemMessage`) when something happened.
pub fn hook(raw: &str) -> Result<Option<String>, String> {
    let payload = crate::hooks::parse_payload(raw)?;
    let (me, cwd) = crate::hooks::ids(&payload)?;
    let msg = match drain(&me, &cwd, Mode::Hook) {
        Ok(r) if r.code == 0 => {
            let v: Value = r
                .stdout
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or(Value::Null);
            let n = |k: &str| v[k]["items"].as_u64().unwrap_or(0);
            if n("push") + n("rollout") == 0 {
                return Ok(None);
            }
            format!("session-master drain: {v}")
        }
        // A member: nothing to do.
        Ok(r) if r.code == 1 => return Ok(None),
        Ok(r) => format!(
            "session-master drain: 失敗（判定不能。push / rollout は実行していない）: {}",
            r.stderr.unwrap_or_default()
        ),
        Err(e) => format!("session-master drain: 判定不能（push / rollout は実行していない）: {e}"),
    };
    Ok(Some(json!({"systemMessage": msg}).to_string()))
}
