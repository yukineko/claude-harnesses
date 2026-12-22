//! parallelguard — a machine-load gate for Claude Code tool calls and a global
//! subagent ledger, enforced by a binary rather than by prose.
//!
//! Freezing this machine takes one thing: too much load at once. Since the
//! user ruling of 2026-12-10 (`parallelguard-load-redesign`) the gate no longer
//! counts Bash calls per session. It measures the machine (PSI + MemAvailable)
//! and acts on that:
//!
//! ```text
//!   PreToolUse                     -> gate          : main Task/Agent + every tool inside a subagent:
//!                                                     wait for headroom, else deny; Task/Agent also
//!                                                     queue FIFO and take a ledger slot.
//!                                                     main's other tools are not blocked by load
//!   PostToolUse(Agent|Task)        -> post          : bind slot to agent id (background)
//!                                                     or release it (foreground)
//!   SubagentStop                   -> subagent-stop : release the agent's slot
//!   SessionStart/UserPromptSubmit/Stop -> boundary  : reclaim dead/expired slots only
//! ```
//!
//! Overload means any PSI `some avg10` >= 60.0 or MemAvailable < 1 GiB. A load
//! that cannot be measured is overload (fail closed). `gate` waits up to
//! `PARALLELGUARD_WAIT_BUDGET_MS` (default 5000 ms, capped by the 10 s hook
//! timeout) for headroom before denying with a message that asks to retry.
//!
//! Only two kinds of call are stopped by load (user ruling 2026-12-22): a new
//! subagent launch (the main session's `Task`/`Agent`, ordered by a FIFO queue;
//! a stale ticket can hold the line up for at most 90 s per ticket, so k stale
//! tickets cost at most k x 90 s) and every tool call made inside a subagent
//! (paused while overloaded; the deny asks to retry the same operation, not to
//! abandon the task). The main session's other tools are not blocked by load:
//! they return at once, wait nothing, and touch neither queue nor ledger, so a
//! prompt or an operation that relieves the load always goes through. The
//! boundary hooks try the ledger lock once and skip the reclaim if it is held.
//!
//! The ledger is machine-wide (all sessions share one slot pool whose size is
//! [`parallelguard::load::admission_limit`]). A background subagent keeps its
//! slot across turn boundaries until `SubagentStop`; a dead owner or the TTL
//! reclaims leaked slots. Slot leaks are the restrictive direction, so the
//! observer hooks (`post`, `subagent-stop`, `boundary`) log errors and exit 0.
//!
//! Test seams (env): `PARALLELGUARD_PROC_ROOT`, `PARALLELGUARD_CORES`,
//! `PARALLELGUARD_STATE_DIR`, `PARALLELGUARD_WAIT_BUDGET_MS`.

mod protection;

use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::time::Duration;

use harness_core::hook;
use harness_core::verdict::Determination;
use parallelguard::config::{self, Thresholds};
use parallelguard::ledger::{self, Acquire, Admit, Ledger};
use parallelguard::load::{self, LoadSample};
use parallelguard::queue::{self, Queue};
use parallelguard::tool_gate::{self, Overload, ToolDecision};

/// Max bytes of the diagnostics log before it is rotated away.
const MAX_EVENT_LOG_BYTES: u64 = 256 * 1024;
const DEFAULT_WAIT_BUDGET_MS: u64 = 5000;
const POLL: Duration = Duration::from_millis(250);
/// Must match `timeout` of the `gate` entry in hooks/hooks.json.
const HOOK_TIMEOUT: Duration = Duration::from_secs(10);
/// subagent 内のツール呼び出しを過負荷で止めるときの deny 理由に添える一時停止の通知（R4）。
const PAUSE_NOTICE: &str = " subagent は過負荷の間、一時停止しています。エラーではありません。\
     タスクを放棄せず、同じ操作をそのまま再試行してください。";
const ENV_STATE_DIR: &str = "PARALLELGUARD_STATE_DIR";

fn main() {
    // shim は native バイナリへの symlink（`.../rustc-wrapper`）。argv[0] の basename が
    // `rustc-wrapper` なら、argv[1..] が rustc とその引数の wrapper として動く（sh を経由しない）。
    if invoked_as_rustc_wrapper() {
        std::process::exit(cmd_rustc_wrapper(1));
    }
    let cmd = std::env::args().nth(1).unwrap_or_default();
    match cmd.as_str() {
        "gate" => std::process::exit(cmd_gate()),
        // cargo `build.rustc-wrapper`: `parallelguard rustc-wrapper <rustc> <args...>`.
        // Waits (never denies) for a machine-wide rustc token, then runs the child
        // and returns its exit code verbatim. A broken token dir degrades to 1.
        "rustc-wrapper" => std::process::exit(cmd_rustc_wrapper(2)),
        "cargo-setup" => std::process::exit(cmd_cargo_setup()),
        // W3 監視プロセス（SessionStart の boundary が起動する。手動実行も可）。
        "monitor" => std::process::exit(cmd_monitor()),
        "post" | "subagent-stop" | "boundary" => {
            let sub = cmd.clone();
            if std::panic::catch_unwind(AssertUnwindSafe(|| cmd_observer(&sub))).is_err() {
                log_event(&state_dir(), &format!("{cmd}: panic (slot may stay held)"));
                eprintln!("parallelguard {cmd}: panicked; the slot may stay held until TTL");
            }
            std::process::exit(0);
        }
        // 閾値の設定 CLI（set / get / reset / show）。gate とは独立に動く（壊れた config の修復口）。
        "config" => {
            let rest: Vec<String> = std::env::args().skip(2).collect();
            std::process::exit(parallelguard::config::run_cli(&rest));
        }
        "status" => {
            print!("{}", render_status());
            std::process::exit(0);
        }
        "--protects" => {
            // The protection statement (backlog 3a8e3b73), readable without
            // triggering the gate. A pure print: no verdict.
            let p = protection::PROTECTION;
            println!("PROTECTS: {}", p.protects);
            println!("AGAINST: {}", p.against);
            println!("GROUNDS: {}", p.grounds);
            std::process::exit(0);
        }
        other => {
            eprintln!(
                "parallelguard: unknown command {other:?}\n\
                 usage: parallelguard <gate|post|subagent-stop|boundary|status|config|rustc-wrapper|--protects>\n\
                 gate/post/subagent-stop/boundary read a Claude Code hook payload on stdin."
            );
            std::process::exit(1);
        }
    }
}

/// Root of the state tree: `$PARALLELGUARD_STATE_DIR` (non-empty, absolute),
/// else `$HOME/.parallelguard/state`, else `./.parallelguard/state`.
fn state_dir() -> PathBuf {
    if let Ok(raw) = std::env::var(ENV_STATE_DIR) {
        let p = PathBuf::from(&raw);
        if !raw.is_empty() && p.is_absolute() {
            return p;
        }
    }
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() => PathBuf::from(home).join(".parallelguard").join("state"),
        _ => PathBuf::from(".parallelguard").join("state"),
    }
}

/// `$PARALLELGUARD_STATE_DIR` が（空でない絶対パスとして）効いていなければ既定の state dir。
fn state_dir_is_default() -> bool {
    match std::env::var(ENV_STATE_DIR) {
        Ok(raw) => raw.is_empty() || !PathBuf::from(&raw).is_absolute(),
        Err(_) => true,
    }
}

/// SessionStart で監視プロセスを detach 起動する。起動するのは
/// `PARALLELGUARD_MONITOR=on`、または未指定/その他で state dir が既定のとき。
/// `off` と、既定でない state dir（テスト等）の未指定では起動しない（events にも何も書かない）。
/// env は子へそのまま継承する。起動できなかったら events に残す（観測 hook なので exit 0）。
fn launch_monitor_if_enabled(root: &Path) {
    let enabled = match std::env::var("PARALLELGUARD_MONITOR").as_deref() {
        Ok("off") => false,
        Ok("on") => true,
        _ => state_dir_is_default(),
    };
    if !enabled {
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            log_event(
                root,
                &format!("monitor: 起動失敗（自身のパスを得られない）: {e}"),
            );
            return;
        }
    };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("monitor");
    match harness_core::boundary::spawn_detached(&mut cmd) {
        Determination::Known(pid) => log_event(root, &format!("monitor: 起動 pid={pid}")),
        Determination::Undetermined(u) => {
            log_event(root, &format!("monitor: 起動失敗: {}", u.reason().as_str()))
        }
    }
}

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(default)
}

/// build scope が置かれる cgroup: `$PARALLELGUARD_BUILD_CGROUP`（絶対パス）、
/// 無ければ user manager 配下の `parallelguard-build.slice`。
fn build_cgroup_root() -> PathBuf {
    if let Some(v) = std::env::var_os("PARALLELGUARD_BUILD_CGROUP") {
        let p = PathBuf::from(v);
        if p.is_absolute() {
            return p;
        }
    }
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").map_or(0, |m| m.uid());
    PathBuf::from(format!(
        "/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/{}",
        parallelguard::scope::BUILD_SLICE
    ))
}

/// 監視プロセス本体。0=正常終了（idle 終了・既に動作中）、非0=判定不能。
fn cmd_monitor() -> i32 {
    use parallelguard::monitor::{self, Monitor, MonitorConfig, SysActuator};
    let root = state_dir();
    if let Err(e) = std::fs::create_dir_all(&root) {
        eprintln!(
            "parallelguard monitor: state dir を作れない（{}）: {e}",
            root.display()
        );
        return 1;
    }
    let _leader = match monitor::try_become_leader(&root) {
        Determination::Known(Some(g)) => g,
        Determination::Known(None) => {
            eprintln!("parallelguard monitor: 既に動作中（monitor.lock を他の監視が保持）");
            return 0;
        }
        Determination::Undetermined(u) => {
            eprintln!(
                "parallelguard monitor: リーダー選出が判定不能: {}",
                u.reason().as_str()
            );
            return 1;
        }
    };
    let proc_root = std::env::var_os("PARALLELGUARD_PROC_ROOT")
        .map_or_else(|| PathBuf::from("/proc"), PathBuf::from);
    let cfg = MonitorConfig {
        proc_root: proc_root.clone(),
        build_root: build_cgroup_root(),
        state_dir: root.clone(),
        note_dir: root.join("notes"),
        self_pid: std::process::id(),
        max_pid_targets: 3,
        max_stop_secs: 600,
        cooldown_secs: 300,
        sessions_dir: std::env::var_os("PARALLELGUARD_CLAUDE_SESSIONS_DIR").map_or_else(
            || {
                std::env::var_os("HOME")
                    .map_or_else(|| PathBuf::from("/nonexistent"), PathBuf::from)
                    .join(".claude")
                    .join("sessions")
            },
            PathBuf::from,
        ),
        escalation: parallelguard::escalation::EscalationPolicy {
            high_at: 90.0,
            sustained_secs: 120,
            min_samples: 6,
        },
        term_grace_secs: 10,
    };
    let mut mon = match Monitor::start(cfg) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("parallelguard monitor: 起動できない: {e}");
            log_event(&root, &format!("monitor: 起動できない: {e}"));
            return 1;
        }
    };
    let interval =
        Duration::from_millis(env_u64("PARALLELGUARD_MONITOR_INTERVAL_MS", 5000).max(10));
    let idle_exit = Duration::from_secs(env_u64("PARALLELGUARD_MONITOR_IDLE_EXIT_SECS", 300));
    let mut act = SysActuator::default();
    let mut idle_since = std::time::Instant::now();
    let mut last_errors: Vec<String> = Vec::new();
    loop {
        let rep = mon.tick(now_secs(), &mut act);
        if rep.disk_event != monitor::DiskEvent::None
            || !rep.stopped.is_empty()
            || !rep.resumed.is_empty()
            || !rep.memory_frozen.is_empty()
            || !rep.memory_thawed.is_empty()
            || rep.escalation.is_some()
        {
            log_event(
                &root,
                &format!(
                    "monitor: disk={:?} cause={:?} stopped={} resumed={} mem_frozen={} mem_thawed={} note={:?} escalation={:?}",
                    rep.disk_event,
                    rep.cause,
                    rep.stopped.len(),
                    rep.resumed.len(),
                    rep.memory_frozen.len(),
                    rep.memory_thawed.len(),
                    rep.note,
                    rep.escalation
                ),
            );
        }
        // 同じエラーの連続は 1 回だけ記録する（build cgroup が未作成の間などの氾濫を避ける）。
        if rep.errors != last_errors {
            for e in &rep.errors {
                log_event(&root, &format!("monitor: error: {e}"));
            }
            last_errors = rep.errors;
        }
        if monitor::claude_present(&proc_root) || !mon.stopped_is_empty() {
            idle_since = std::time::Instant::now();
        } else if idle_since.elapsed() >= idle_exit {
            return 0;
        }
        std::thread::sleep(interval);
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn queue_at(root: &Path) -> Queue {
    Queue::new(root.join("queue"))
}

fn ledger_at(root: &Path) -> Ledger {
    Ledger::new(root.join("subagents"))
}

/// Load sample from `$PARALLELGUARD_PROC_ROOT` (else the host: `/proc`, or
/// the macOS measurements of `load_macos`) with cores from
/// `$PARALLELGUARD_CORES` (else `available_parallelism`). A set-but-unparseable
/// core count is unmeasured (`None`), never a default.
fn sample() -> LoadSample {
    let cores = match std::env::var("PARALLELGUARD_CORES") {
        Ok(v) => v.trim().parse::<u32>().ok(),
        Err(_) => std::thread::available_parallelism()
            .ok()
            .and_then(|n| u32::try_from(n.get()).ok()),
    };
    match std::env::var_os("PARALLELGUARD_PROC_ROOT").filter(|v| !v.is_empty()) {
        Some(root) => load::sample_from_proc(Path::new(&root), cores),
        None => load::sample_host(cores),
    }
}

fn wait_budget() -> Duration {
    let ms = std::env::var("PARALLELGUARD_WAIT_BUDGET_MS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(DEFAULT_WAIT_BUDGET_MS);
    Duration::from_millis(ms)
}

/// Parse a hook payload from stdin. `Err` carries the reason (unreadable or
/// not a JSON object).
fn read_payload() -> Result<serde_json::Value, String> {
    let raw = hook::try_read_stdin().map_err(|e| format!("stdin を読めない: {e}"))?;
    match serde_json::from_str::<serde_json::Value>(&raw) {
        Ok(v) if v.is_object() => Ok(v),
        Ok(_) => Err("payload が JSON object ではない".to_string()),
        Err(e) => Err(format!("payload を parse できない: {e}")),
    }
}

/// `transcript_path`（`.../<session_id>.jsonl`）から `.jsonl` を除いたセッションディレクトリ。
fn session_dir_of(transcript_path: &str) -> Option<std::path::PathBuf> {
    let stem = transcript_path.strip_suffix(".jsonl")?;
    if stem.is_empty() {
        return None;
    }
    Some(std::path::PathBuf::from(stem))
}

fn field<'a>(v: &'a serde_json::Value, key: &str) -> &'a str {
    v.get(key).and_then(|x| x.as_str()).unwrap_or("")
}

// ------------------------------------------------------------------- gate

/// PreToolUse entry point. A deny is JSON on stdout (exit 0); if stdout cannot
/// carry it, the reason goes to stderr with exit 2, which also blocks. Allow
/// writes nothing.
fn cmd_gate() -> i32 {
    let decision = match std::panic::catch_unwind(AssertUnwindSafe(decide)) {
        Ok(d) => d,
        Err(_) => ToolDecision::Deny(
            "parallelguard: ゲート自体が異常終了したため負荷を判定できません。この呼び出しは実行されて\
             いません。時間を空けて再試行してください。繰り返す場合はクラッシュとして報告してください。"
                .to_string(),
        ),
    };
    if let ToolDecision::Deny(reason) = &decision {
        log_event(&state_dir(), &format!("deny: {reason}"));
    }
    let emitted = std::panic::catch_unwind(AssertUnwindSafe(|| emit(&decision)));
    match (emitted, &decision) {
        (Ok(Ok(())), _) => 0,
        (Ok(Err(e)), ToolDecision::Deny(reason)) => block_via_stderr(reason, &e.to_string()),
        (Err(_), ToolDecision::Deny(reason)) => block_via_stderr(reason, "panic in emit"),
        (Ok(Err(_)) | Err(_), ToolDecision::Allow) => block_via_stderr(
            "parallelguard: the gate's output path failed while allowing",
            "emit failure",
        ),
    }
}

/// Fallible stdout write for the decision; Allow prints nothing.
fn emit(decision: &ToolDecision) -> std::io::Result<()> {
    use std::io::Write;
    if let ToolDecision::Deny(reason) = decision {
        let mut out = std::io::stdout().lock();
        writeln!(out, "{}", deny_json(reason))?;
        out.flush()?;
    }
    Ok(())
}

/// Fallback block when stdout cannot carry the deny JSON: reason on stderr and
/// exit code 2 (a blocking PreToolUse result). A failed stderr write is
/// ignored because the exit code alone still blocks.
fn block_via_stderr(reason: &str, stdout_failure: &str) -> i32 {
    use std::io::Write;
    let mut err = std::io::stderr().lock();
    let _ = writeln!(
        err,
        "{reason}\n(parallelguard: the deny could not be written to stdout: {stdout_failure}; \
         blocking via exit code 2 instead)"
    );
    let _ = err.flush();
    2
}

/// The one-line JSON Claude Code reads from a PreToolUse hook's stdout.
fn deny_json(reason: &str) -> String {
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    })
    .to_string()
}

fn decide() -> ToolDecision {
    let payload = match read_payload() {
        Ok(p) => p,
        Err(why) => {
            return ToolDecision::Deny(format!(
                "parallelguard: 入力を判定できないため保留しました（{why}）。再試行してください。"
            ))
        }
    };
    let tool_name = field(&payload, "tool_name");
    if tool_name.is_empty() {
        return ToolDecision::Deny(
            "parallelguard: payload に tool_name が無く判定できないため保留しました。再試行してください。"
                .to_string(),
        );
    }
    // 閾値は呼び出しごとに読み直す。壊れていれば即 deny（待たない。既定値へ黙って戻さない）。
    // 修復用の狭い例外だけが通る。overload / queue / ledger より前に判定する。
    let thr = match config::load() {
        Ok(l) => l.thresholds,
        Err(cause) => return broken_config_decision(&payload, tool_name, &cause),
    };
    let overload = Overload {
        psi_deny_at: thr.psi_deny_at,
        mem_available_min_kib: thr.mem_available_min_kib,
    };
    // 振り分け（2026-12-22 裁定 R1/R4）: 負荷で止めるのは Agent / Task の起動と subagent 内の
    // ツール呼び出しだけ。main の Agent / Task 以外は待たず・止めず・列と台帳にも触れない。
    // main か subagent か判別できない payload は subagent 扱い（判定不能は制限側）。
    let is_agent_tool = ledger::consumes_slot(tool_name);
    let in_subagent = hook::payload_is_subagent(&payload.to_string());
    if !is_agent_tool && !in_subagent {
        return ToolDecision::Allow;
    }
    let mut sampler = sample;
    if !is_agent_tool {
        // subagent 内の Agent / Task 以外: 予算内だけ待ち、下がらなければ一時停止（deny）。
        // 列にも台帳にも触れない（session_id も要求しない）。
        return match tool_gate::wait_for_headroom(
            &mut sampler,
            &overload,
            wait_budget(),
            POLL,
            HOOK_TIMEOUT,
        ) {
            ToolDecision::Allow => ToolDecision::Allow,
            ToolDecision::Deny(r) => ToolDecision::Deny(format!("{r}{PAUSE_NOTICE}")),
        };
    }
    let pause = if in_subagent { PAUSE_NOTICE } else { "" };
    let session = field(&payload, "session_id");
    if session.is_empty() {
        return ToolDecision::Deny(
            "parallelguard: payload に session_id が無く順番待ちの列に並べないため保留しました。\
             再試行してください。"
                .to_string(),
        );
    }
    let queue = queue_at(&state_dir());
    let owner = owner_pid();
    if let ToolDecision::Deny(r) =
        tool_gate::wait_for_headroom(&mut sampler, &overload, wait_budget(), POLL, HOOK_TIMEOUT)
    {
        return match queue.enqueue(session, owner, now_secs()) {
            Ok(pos) => ToolDecision::Deny(format!(
                "{r}{pause} 順番待ちの列に並びました（前に {pos} 人）。先頭から順に通します。再試行してください。"
            )),
            Err(e) => ToolDecision::Deny(format!(
                "parallelguard: 順番待ちの列を更新できないため保留しました（{e}）。{r} 再試行してください。"
            )),
        };
    }
    // Load is fine, but a non-empty queue still orders Agent / Task (user ruling 2026-12-22
    // 「先頭から順に通す」): only the head passes; a session behind the head, or not in the
    // queue yet, is (re-)enqueued at its place / the tail and denied with "前に N 人".
    // An unreadable queue file still denies (cannot determine).
    let held_head = match queue.turn(session, now_secs()) {
        Ok(queue::Turn::Empty) => false,
        Ok(queue::Turn::Head) => {
            if let Err(e) = queue.remove(session) {
                return ToolDecision::Deny(format!(
                    "parallelguard: 順番待ちの列から外せないため保留しました（{e}）。再試行してください。"
                ));
            }
            true
        }
        Ok(queue::Turn::Behind(_) | queue::Turn::Absent) => {
            // enqueue keeps an existing place (and refreshes its last_seen), else appends.
            return match queue.enqueue(session, owner, now_secs()) {
                Ok(pos) => ToolDecision::Deny(format!(
                    "parallelguard: 順番待ちの列に先客がいるため保留しました（前に {pos} 人）。{pause} \
                     先頭から順に通します。再試行してください。"
                )),
                Err(e) => ToolDecision::Deny(format!(
                    "parallelguard: 順番待ちの列を更新できないため保留しました（{e}）。再試行してください。"
                )),
            };
        }
        Err(e) => {
            return ToolDecision::Deny(format!(
                "parallelguard: 順番待ちの列を判定できないため保留しました（{e}）。再試行してください。"
            ));
        }
    };
    // A head that was removed but then denied below must keep its turn: put it
    // back at the FRONT (not the tail) so a full ledger never costs the place.
    let decision = admit_after_queue(&payload, tool_name, session, owner, &thr);
    if held_head {
        if let ToolDecision::Deny(r) = &decision {
            return match queue.enqueue_front(session, owner, now_secs()) {
                Ok(_) => ToolDecision::Deny(format!(
                    "{r} 順番は保持しています（先頭）。再試行してください。"
                )),
                Err(e) => ToolDecision::Deny(format!(
                    "{r} 順番を戻せませんでした（{e}）。再試行してください。"
                )),
            };
        }
    }
    decision
}

/// 壊れた config 下の gate 判定。deny が既定。例外は Bash の「この gate バイナリの
/// `config ...` 単純コマンド 1 つ」だけ（`repair_exception`）。deny の reason には
/// 修復コマンド（`<exe> config reset --all`）を逐語で入れる。
fn broken_config_decision(
    payload: &serde_json::Value,
    tool_name: &str,
    cause: &str,
) -> ToolDecision {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| std::fs::canonicalize(p).ok());
    if let Some(exe) = &exe {
        if repair_exception(payload, tool_name, exe) {
            return ToolDecision::Allow;
        }
    }
    let how = match &exe {
        Some(e) => format!(
            "修復するには Bash でそのまま `{} config reset --all` を実行してください（`config show` で原因を確認できます）。",
            e.display()
        ),
        None => "gate バイナリのパスを取得できないため自動修復の例外も使えません。\
                 人間が config を直してください。"
            .to_string(),
    };
    ToolDecision::Deny(format!(
        "parallelguard: config: ERROR {cause} — 閾値の設定が壊れているため、判定不能として{tool_name}を保留しました（既定値へは戻しません）。{how}"
    ))
}

/// 例外: Bash で、command が単純コマンド 1 つ（全文字が `[A-Za-z0-9_./:=+-]` か単一の空白/タブ区切り）、
/// 第 1 語が絶対パスで canonicalize すると実行中の gate バイナリと同一、第 2 語が `config`。
/// それ以外（quote・glob・`;&|<>$` `` ` `` ・改行・重複区切り・相対/別パス）は全て例外ではない。
fn repair_exception(payload: &serde_json::Value, tool_name: &str, exe: &Path) -> bool {
    if tool_name != "Bash" {
        return false;
    }
    let Some(cmd) = payload
        .get("tool_input")
        .and_then(|i| i.get("command"))
        .and_then(|c| c.as_str())
    else {
        return false;
    };
    let word_ok = |c: char| c.is_ascii_alphanumeric() || "_./:=+-".contains(c);
    if !cmd.chars().all(|c| word_ok(c) || c == ' ' || c == '\t') {
        return false;
    }
    let words: Vec<&str> = cmd.split([' ', '\t']).collect();
    if words.len() < 2 || words.iter().any(|w| w.is_empty()) || words[1] != "config" {
        return false;
    }
    if !words[0].starts_with('/') {
        return false;
    }
    std::fs::canonicalize(words[0]).is_ok_and(|p| p == exe)
}

/// Ledger step after the queue let this session through.
fn admit_after_queue(
    payload: &serde_json::Value,
    tool_name: &str,
    session: &str,
    owner: u32,
    thr: &Thresholds,
) -> ToolDecision {
    if !ledger::consumes_slot(tool_name) {
        return ToolDecision::Allow;
    }
    let tool_use_id = field(payload, "tool_use_id");
    if tool_use_id.is_empty() {
        return ToolDecision::Deny(
            "parallelguard: subagent 起動に tool_use_id が無く台帳へ登録できないため保留しました。\
             再試行してください。"
                .to_string(),
        );
    }
    // Re-sample for the limit: the headroom check above may have waited.
    let limit = load::admission_limit_with(&sample(), thr);
    let req = Acquire {
        session_id: session,
        tool_name,
        tool_use_id,
        owner_pid: owner,
    };
    // slot の実体（subagent の meta.json）を観測する場所。`transcript_path` が無ければ None
    // （その slot は従来どおり owner と TTL だけで判定される）。
    let session_dir = session_dir_of(field(payload, "transcript_path"));
    match ledger_at(&state_dir()).acquire_in(&req, session_dir.as_deref(), limit, now_secs()) {
        Admit::Allow => ToolDecision::Allow,
        Admit::Deny(r) => ToolDecision::Deny(r),
    }
}

/// PID of the nearest `claude` ancestor of this hook process, else 0 (the
/// ledger treats 0 as alive; the TTL still reclaims). Reads `/proc/<pid>/stat`
/// through the fallible boundary; an unreadable link ends the walk.
fn owner_pid() -> u32 {
    let mut pid = std::process::id();
    for _ in 0..64 {
        let path = PathBuf::from(format!("/proc/{pid}/stat"));
        let Determination::Known(Some(text)) = harness_core::boundary::read_to_string(&path) else {
            return 0;
        };
        let Some((comm, ppid)) = parse_stat(&text) else {
            return 0;
        };
        if pid != std::process::id() && comm == "claude" {
            return pid;
        }
        if ppid <= 1 {
            return 0;
        }
        pid = ppid;
    }
    0
}

/// `(comm, ppid)` from a `/proc/<pid>/stat` line. comm may contain spaces and
/// parentheses, so split on the LAST `)`.
fn parse_stat(text: &str) -> Option<(String, u32)> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close < open {
        return None;
    }
    let comm = text[open + 1..close].to_string();
    let mut rest = text[close + 1..].split_whitespace();
    let _state = rest.next()?;
    let ppid = rest.next()?.parse::<u32>().ok()?;
    Some((comm, ppid))
}

// ------------------------------------------------------- observer hooks

/// `post` / `subagent-stop` / `boundary`: no permission channel, so errors go
/// to stderr and the event log and the hook exits 0. A slot that stays held is
/// the restrictive direction.
fn cmd_observer(sub: &str) {
    let root = state_dir();
    let fail = |why: String| {
        log_event(&root, &format!("{sub}: {why}"));
        eprintln!("parallelguard {sub}: {why}");
    };
    let payload = match read_payload() {
        Ok(p) => p,
        Err(why) => return fail(why),
    };
    if sub == "boundary" && field(&payload, "hook_event_name") == "SessionStart" {
        refresh_shim(&root);
        launch_monitor_if_enabled(&root);
    }
    let ledger = ledger_at(&root);
    let session = field(&payload, "session_id");
    let res = match sub {
        "post" => {
            let tool_use_id = field(&payload, "tool_use_id");
            let resp = payload.get("tool_response");
            let is_async = resp.is_some_and(|r| {
                r.get("status").and_then(|s| s.as_str()) == Some("async_launched")
                    || r.get("isAsync").and_then(serde_json::Value::as_bool) == Some(true)
            });
            if is_async {
                let agent_id = resp.map_or("", |r| field(r, "agentId"));
                if agent_id.is_empty() {
                    return fail("async 起動なのに agentId が無い（slot は TTL まで保持）".into());
                }
                ledger.bind_background(session, tool_use_id, agent_id)
            } else {
                ledger.release_foreground(session, tool_use_id)
            }
        }
        "subagent-stop" => {
            let agent_id = field(&payload, "agent_id");
            if agent_id.is_empty() {
                return fail("agent_id が無く slot を解放できない".into());
            }
            ledger.release_agent(agent_id)
        }
        // boundary は人間の prompt を止めない（R5）: 台帳ロックは 1 回だけ試し、取れなければ回収を見送る。
        _ => ledger.session_boundary_nowait(now_secs()),
    };
    if let Err(e) = res {
        fail(format!("台帳 IO 失敗: {e}"));
    }
}

/// argv[0] の basename が `rustc-wrapper`（shim symlink 経由の起動）か。
fn invoked_as_rustc_wrapper() -> bool {
    std::env::args_os().next().is_some_and(|a| {
        std::path::Path::new(&a).file_name() == Some(std::ffi::OsStr::new("rustc-wrapper"))
    })
}

/// SessionStart: cargo の rustc-wrapper shim を今の plugin を指すよう書き直す。観測 hook なので
/// 失敗してもブロックせず、events.jsonl に「shim」を含む行で残す。
fn refresh_shim(root: &Path) {
    let res = match std::env::var("CLAUDE_PLUGIN_ROOT") {
        Ok(pr) if !pr.is_empty() => {
            parallelguard::shim::shim_dir().and_then(|d| parallelguard::shim::write_shim(&d, &pr))
        }
        _ => Err("CLAUDE_PLUGIN_ROOT が未設定".to_owned()),
    };
    if let Err(why) = res {
        log_event(root, &format!("shim: 書き直せない: {why}"));
        eprintln!("parallelguard boundary: shim を書き直せない: {why}");
    }
}

// ----------------------------------------------------------------- status

/// Append one diagnostic line. Best-effort: the log is an observability aid,
/// never an input to a decision, so a failed write cannot change a verdict.
fn log_event(root: &Path, line: &str) {
    use std::io::Write;
    let path = root.join("events.jsonl");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() > MAX_EVENT_LOG_BYTES {
            let _ = std::fs::remove_file(&path);
        }
    }
    if std::fs::create_dir_all(root).is_err() {
        return;
    }
    let record = serde_json::json!({ "at": now_secs(), "msg": line }).to_string();
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{record}");
    }
}

fn fmt_opt<T: std::fmt::Display>(v: Option<T>) -> String {
    v.map_or_else(|| "UNKNOWN(測定不能)".to_string(), |x| x.to_string())
}

/// Operator readout: the subagent ledger live count and the current load.
/// An unreadable ledger or unmeasurable value prints UNKNOWN, never 0.
fn render_status() -> String {
    render_status_at(&state_dir(), &sample())
}

fn render_status_at(root: &Path, s: &LoadSample) -> String {
    let mut out = String::new();
    out.push_str(&format!("state dir: {}\n", root.display()));
    let loaded = config::load();
    match &loaded {
        Ok(l) => {
            out.push_str(&format!(
                "config: {} ({} key(s) set)\n",
                l.path.display(),
                l.explicit.iter().filter(|e| **e).count()
            ));
            out.push_str(&format!(
                "overload at: PSI some avg10 >= {:.1} or MemAvailable < {} KiB\n",
                l.thresholds.psi_deny_at, l.thresholds.mem_available_min_kib
            ));
            for k in config::loosened_keys(&l.thresholds) {
                out.push_str(&format!("LOOSENED {k} (looser than the default)\n"));
            }
        }
        Err(e) => {
            out.push_str(&format!("config: ERROR {e}\n"));
            out.push_str("overload at: UNKNOWN (config: ERROR — the gate denies every call)\n");
        }
    }
    out.push_str(&format!(
        "load: cpu={} memory={} io={} MemAvailable(KiB)={} cores={}\n",
        fmt_opt(s.cpu_some_avg10),
        fmt_opt(s.memory_some_avg10),
        fmt_opt(s.io_some_avg10),
        fmt_opt(s.mem_available_kib),
        fmt_opt(s.cores),
    ));
    match &loaded {
        // 壊れた config: 上限 1（判定不能は制限側。低負荷でも上限なしにしない）。
        Err(_) => out.push_str("subagent admission limit: 1\n"),
        Ok(l) if load::is_low_load_with(s, &l.thresholds) => {
            out.push_str("subagent admission limit: 上限なし（低負荷）\n");
        }
        Ok(l) => out.push_str(&format!(
            "subagent admission limit: {}\n",
            load::admission_limit_with(s, &l.thresholds)
        )),
    }
    match ledger_at(root).live_count(now_secs()) {
        Ok(n) => out.push_str(&format!("subagents live: {n}\n")),
        Err(e) => out.push_str(&format!(
            "subagents live: UNKNOWN — 台帳を読めない ({e})。0 ではない。\n"
        )),
    }
    out
}

/// `rustc-wrapper` subcommand. Lock files are not used: the wrapper waits until the live
/// `parallelguard rustc-wrapper` processes in `/proc` (oldest first) include itself in the top N
/// ([`parallelguard::rustc_token::may_run`]). N = `$PARALLELGUARD_RUSTC_TOKENS` when it parses
/// to a positive integer, else [`parallelguard::rustc_token::token_limit`] from the
/// current machine sample (unmeasurable → 1). An unparseable override falls back
/// to the measured limit, never to "unlimited". `$PARALLELGUARD_RUSTC_TOKEN_MODE=procscan`
/// pins N to 1. The scanned root is always `$PARALLELGUARD_PROC_ROOT` (default `/proc`).
/// Every wait is bounded by `$PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS` (default 600); on
/// reaching it rustc is not started and the exit code is 124.
fn cmd_rustc_wrapper(skip: usize) -> i32 {
    use parallelguard::rustc_token::{run_wrapper_scoped, token_limit, TokenPool};
    use parallelguard::scope::{self, ScopePlan};
    let argv: Vec<std::ffi::OsString> = std::env::args_os().skip(skip).collect();
    let root = std::env::var_os("PARALLELGUARD_PROC_ROOT").map_or_else(
        || std::path::PathBuf::from("/proc"),
        std::path::PathBuf::from,
    );
    // rustc を build 用 cgroup scope に入れる計画。scope を作れないなら limit=1 に縮退して
    // scope なしで走らせる（制限なし並列にはしない。理由は stderr に 1 行）。
    let plan = scope::plan(
        std::env::var("PARALLELGUARD_SYSTEMD_RUN").ok().as_deref(),
        &root,
        &state_dir(),
        now_secs(),
    );
    let (prefix, degraded) = match plan {
        ScopePlan::Off => (Vec::new(), false),
        ScopePlan::Scope { prefix } => (prefix, false),
        ScopePlan::Degraded { reason } => {
            eprintln!(
                "parallelguard: systemd-run の scope を使えないため縮退（同時 rustc 数 1・scope なし）: {reason}"
            );
            (Vec::new(), true)
        }
    };
    let pool = if degraded
        || std::env::var("PARALLELGUARD_RUSTC_TOKEN_MODE").as_deref() == Ok("procscan")
    {
        TokenPool::open_procscan_only(&root)
    } else {
        let limit = std::env::var("PARALLELGUARD_RUSTC_TOKENS")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .filter(|n| *n > 0)
            .unwrap_or_else(|| {
                let s = parallelguard::load::sample_now();
                token_limit(s.cores, s.mem_available_kib)
            });
        TokenPool::open_scan(&root, limit)
    };
    let timeout = parallelguard::rustc_token::procscan_timeout_from(
        std::env::var("PARALLELGUARD_RUSTC_WAIT_TIMEOUT_SECS")
            .ok()
            .as_deref(),
    );
    run_wrapper_scoped(&pool, timeout, &argv, &prefix)
}

/// `cargo-setup` subcommand: `$CARGO_HOME/config.toml`（既定 `$HOME/.cargo`）の
/// `[build] rustc-wrapper` に shim の絶対パスを設定する。別の wrapper・壊れた TOML は拒否（非 0・不変）。
fn cmd_cargo_setup() -> i32 {
    use parallelguard::shim::{cargo_setup, shim_dir, Setup, SHIM_NAME};
    let ch = std::env::var_os("CARGO_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".cargo"))
        });
    let (Some(ch), Ok(dir)) = (ch, shim_dir()) else {
        eprintln!("parallelguard cargo-setup: CARGO_HOME/HOME か shim の置き場所を決められない");
        return 1;
    };
    match cargo_setup(&ch, &dir.join(SHIM_NAME)) {
        Ok(Setup::Written) => {
            println!(
                "parallelguard cargo-setup: {}/config.toml に rustc-wrapper を設定した",
                ch.display()
            );
            0
        }
        Ok(Setup::AlreadySet) => {
            println!("parallelguard cargo-setup: 設定済み（変更なし）");
            0
        }
        Err(why) => {
            eprintln!("parallelguard cargo-setup: 拒否: {why}");
            1
        }
    }
}
