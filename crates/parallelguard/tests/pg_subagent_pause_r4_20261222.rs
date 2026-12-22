//! RED(pg-subagent-only R4): subagent の中から呼ばれたツール（payload に agent_id / agent_type）は、
//! ツールの種類に関係なく過負荷なら予算内だけ待ち、下がらなければ「一時停止」として deny する。
//!
//! DOES NOT PROVE:
//! - Agent / Task（新規起動）の R2 の順番待ち文言（A2）。ここでは Agent / Task を突かない。
//! - main セッション（payload に agent_id / agent_type が無い）の挙動。
//! - 負荷が測れない場合・JSON として読めない payload・agent_id が null / 空文字の payload の deny
//!   （R4 の別 acceptance。本ファイルは突かない）。
//! - hook timeout 上限（A6 の上限側）と、pause 中に台帳 slot を保持すること。
//! - 実機の /proc や実 Claude Code の payload 形（fake /proc と手書き payload だけを使う）。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 300;
const TOOLS: [&str; 5] = ["Bash", "Read", "Edit", "Write", "TaskStop"];

fn psi(v: f64) -> String {
    format!(
        "some avg10={v:.2} avg60=0.08 avg300=0.51 total=356207756\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n"
    )
}

fn fake_proc(dir: &Path, cpu: f64, mem_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi(cpu)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi(0.0)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(0.0)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal:       16000000 kB\nMemAvailable:    {mem_kib} kB\n"),
    )
    .unwrap();
}

const GOOD_MEM: u64 = 8_000_000;
const OVERLOAD: f64 = 99.0;
const IDLE: f64 = 1.0;

fn spawn_gate(proc_root: &Path, state: &Path, body: &str) -> std::process::Child {
    let mut c = Command::new(BIN)
        .arg("gate")
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", "4")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", BUDGET_MS.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    c
}

fn gate(proc_root: &Path, state: &Path, body: &str) -> Output {
    spawn_gate(proc_root, state, body).wait_with_output().unwrap()
}

fn payload(extra: serde_json::Value, tool: &str) -> String {
    let mut v = serde_json::json!({
        "session_id": "sess-sub", "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": "tu-1",
        "tool_input": {"command": "true"},
    });
    for (k, val) in extra.as_object().unwrap() {
        v[k] = val.clone();
    }
    v.to_string()
}

fn sub_payload(tool: &str) -> String {
    payload(serde_json::json!({"agent_id": "agent-abc", "agent_type": "general-purpose"}), tool)
}

fn deny_reason(o: &Output) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).ok()?;
    if o.status.code() != Some(0) || v["hookSpecificOutput"]["permissionDecision"] != "deny" {
        return None;
    }
    v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .map(str::to_string)
}

fn is_allow(o: &Output) -> bool {
    o.status.code() == Some(0) && deny_reason(o).is_none()
}

fn assert_r4_reason(tool: &str, o: &Output) {
    let r = deny_reason(o).unwrap_or_else(|| panic!("{tool}: deny のはず: {o:?}"));
    assert!(r.contains("過負荷"), "{tool}: 「過負荷」が無い: {r}");
    assert!(r.contains("一時停止"), "{tool}: 「一時停止」が無い: {r}");
    assert!(r.contains("再試行"), "{tool}: 「再試行」が無い: {r}");
    assert!(
        r.contains("放棄"),
        "{tool}: 「タスクを放棄せず」の趣旨（放棄）が無い: {r}"
    );
    assert!(
        r.contains("そのまま") || r.contains("同じ操作"),
        "{tool}: 「同じ操作をそのまま再試行」の趣旨が無い: {r}"
    );
}

fn snapshot(root: &Path) -> BTreeMap<PathBuf, String> {
    fn walk(dir: &Path, root: &Path, out: &mut BTreeMap<PathBuf, String>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else {
                if p.file_name().is_some_and(|n| n == "events.jsonl") {
                    continue; // 監査ログ。queue / 台帳ではない
                }
                out.insert(
                    p.strip_prefix(root).unwrap().to_path_buf(),
                    String::from_utf8_lossy(&std::fs::read(&p).unwrap_or_default()).into_owned(),
                );
            }
        }
    }
    let mut m = BTreeMap::new();
    walk(root, root, &mut m);
    m
}

#[test]
fn overloaded_subagent_is_paused_for_every_tool_kind() {
    for tool in TOOLS {
        let p = tempfile::tempdir().unwrap();
        let s = tempfile::tempdir().unwrap();
        fake_proc(p.path(), OVERLOAD, GOOD_MEM);
        let o = gate(p.path(), s.path(), &sub_payload(tool));
        assert_r4_reason(tool, &o);
    }
}

#[test]
fn low_memory_subagent_is_paused_with_the_same_wording() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), IDLE, 512 * 1024); // 512 MiB < 1 GiB
    let o = gate(p.path(), s.path(), &sub_payload("Read"));
    assert_r4_reason("Read(mem<1GiB)", &o);
}

#[test]
fn agent_type_only_payload_is_treated_as_subagent() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), OVERLOAD, GOOD_MEM);
    let body = payload(serde_json::json!({"agent_type": "general-purpose"}), "Bash");
    let o = gate(p.path(), s.path(), &body);
    assert_r4_reason("Bash(agent_type only)", &o);
}

#[test]
fn subagent_is_allowed_when_load_drops_within_the_budget() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), OVERLOAD, GOOD_MEM);
    // 予算(300ms)の途中で負荷を下げる。待たずに deny する実装は ここで落ちる。
    let child = spawn_gate(p.path(), s.path(), &sub_payload("Edit"));
    std::thread::sleep(Duration::from_millis(100));
    fake_proc(p.path(), IDLE, GOOD_MEM);
    let o = child.wait_with_output().unwrap();
    assert!(is_allow(&o), "予算内に下がれば allow: {o:?}");
}

#[test]
fn subagent_is_allowed_under_normal_load_for_every_tool_kind() {
    for tool in TOOLS {
        let p = tempfile::tempdir().unwrap();
        let s = tempfile::tempdir().unwrap();
        fake_proc(p.path(), IDLE, GOOD_MEM);
        let o = gate(p.path(), s.path(), &sub_payload(tool));
        assert!(is_allow(&o), "{tool}: 平常負荷は allow: {o:?}");
    }
}

#[test]
fn subagent_non_agent_tools_leave_queue_and_ledger_untouched() {
    for (cpu, label) in [(OVERLOAD, "overload-deny"), (IDLE, "idle-allow")] {
        let p = tempfile::tempdir().unwrap();
        let s = tempfile::tempdir().unwrap();
        // 既存の ticket / 台帳を先に作る（既存ファイルを書き換えないことも見る）。
        let mut seed = Command::new(BIN)
            .arg("gate")
            .env("PARALLELGUARD_PROC_ROOT", p.path())
            .env("PARALLELGUARD_STATE_DIR", s.path())
            .env("PARALLELGUARD_CORES", "4")
            .env("PARALLELGUARD_WAIT_BUDGET_MS", "0")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        fake_proc(p.path(), OVERLOAD, GOOD_MEM);
        let other = payload(serde_json::json!({}), "Agent").replace("sess-sub", "sess-other");
        seed.stdin.take().unwrap().write_all(other.as_bytes()).unwrap();
        let _ = seed.wait_with_output().unwrap();

        fake_proc(p.path(), cpu, GOOD_MEM);
        let before = snapshot(s.path());
        assert!(!before.is_empty(), "{label}: 前提: seed が状態ファイルを作る");
        for tool in TOOLS {
            let _ = gate(p.path(), s.path(), &sub_payload(tool));
        }
        let after = snapshot(s.path());
        assert_eq!(
            before, after,
            "{label}: subagent の非 Agent/Task は queue.json / 台帳を変えない"
        );
    }
}
