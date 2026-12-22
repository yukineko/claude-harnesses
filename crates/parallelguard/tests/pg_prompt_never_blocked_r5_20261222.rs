#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R5 (pg-subagent-only, ユーザー必須条件 2026-12-22): 過負荷でも、人間の prompt と main の
//! 負荷対策の操作は parallelguard に止められない。
//!
//! 経路: 実バイナリ（CARGO_BIN_EXE_parallelguard）を偽 /proc（PARALLELGUARD_PROC_ROOT）・
//! 隔離 state dir で起動する。SessionStart が monitor を起動しないよう PARALLELGUARD_MONITOR=off。
//!
//! DOES NOT PROVE: 偽 PSI による判定ロジックの観測であり、実負荷下で hook の起動時間
//! （プロセス起動・ディスク・スケジューリング）が 2000 ms に収まることは証明しない
//! （spec A10: 実負荷下の確認は事後確認の項目）。

use std::fs::File;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const LIMIT: Duration = Duration::from_millis(2000);

fn psi(v: f64) -> String {
    format!("some avg10={v:.2} avg60=0.08 avg300=0.51 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n")
}

/// 過負荷: cpu PSI 90（>= 60）かつ MemAvailable 512 MiB（< 1 GiB）。
fn overloaded_proc(dir: &Path) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi(90.0)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi(0.0)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(0.0)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        "MemTotal:       8000000 kB\nMemAvailable:    524288 kB\n",
    )
    .unwrap();
}

fn run(proc_root: &Path, state: &Path, sub: &str, body: &str) -> (Output, Duration) {
    let t = Instant::now();
    let mut child = Command::new(BIN)
        .arg(sub)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", state)
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", "4")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", "300")
        .env("PARALLELGUARD_MONITOR", "off")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut si = child.stdin.take().unwrap();
        si.write_all(body.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    (out, t.elapsed())
}

fn show(o: &Output, el: Duration) -> String {
    format!(
        "code={:?} elapsed={el:?} stdout={} stderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn boundary_payload(event: &str) -> String {
    serde_json::json!({"session_id": "r5-main", "hook_event_name": event, "prompt": "hi"})
        .to_string()
}

fn tool_payload(tool: &str, input: serde_json::Value) -> String {
    serde_json::json!({
        "session_id": "r5-main", "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": "t1", "tool_input": input,
    })
    .to_string()
}

fn assert_boundary_ok(proc_root: &Path, state: &Path, event: &str, what: &str) {
    let (o, el) = run(proc_root, state, "boundary", &boundary_payload(event));
    let m = show(&o, el);
    assert_eq!(o.status.code(), Some(0), "{what} {event}: {m}");
    assert!(
        !String::from_utf8_lossy(&o.stdout).contains("block"),
        "{what} {event} must not block: {m}"
    );
    assert!(el < LIMIT, "{what} {event} must return < 2000ms: {m}");
}

#[test]
fn boundary_never_blocks_under_overload() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    for ev in ["UserPromptSubmit", "Stop", "SessionStart"] {
        assert_boundary_ok(p.path(), s.path(), ev, "overload");
    }
}

#[test]
fn boundary_returns_fast_while_ledger_lock_is_held_by_another_process() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    // 台帳は `<state>/subagents/`（main.rs ledger_at）。ledger.lock はその中。
    std::fs::create_dir_all(s.path().join("subagents")).unwrap();
    let held = File::create(s.path().join("subagents/ledger.lock")).unwrap();
    held.lock().unwrap();
    for ev in ["UserPromptSubmit", "Stop", "SessionStart"] {
        assert_boundary_ok(p.path(), s.path(), ev, "ledger.lock held");
    }
    drop(held);
}

#[test]
fn main_load_relief_tools_pass_under_overload() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    overloaded_proc(p.path());
    let cases = [
        ("TaskStop", serde_json::json!({"task_id": "abc"})),
        ("Bash", serde_json::json!({"command": "kill 1234"})),
        ("Bash", serde_json::json!({"command": "ps aux"})),
        ("Read", serde_json::json!({"file_path": "/etc/hostname"})),
    ];
    for (tool, input) in cases {
        let (o, el) = run(p.path(), s.path(), "gate", &tool_payload(tool, input.clone()));
        let m = format!("{tool} {input}: {}", show(&o, el));
        assert_eq!(o.status.code(), Some(0), "{m}");
        assert!(o.stdout.is_empty(), "stdout must be empty: {m}");
        assert!(el < LIMIT, "must return < 2000ms: {m}");
    }
}
