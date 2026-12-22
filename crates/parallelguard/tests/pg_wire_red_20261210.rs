//! RED(pg-wire): load gate / subagent ledger を Claude Code hook へ配線する契約。
//! 実バイナリを fake /proc と temp state dir で駆動する。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const BUDGET_MS: u64 = 300;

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
        format!("MemTotal:       8000000 kB\nMemAvailable:    {mem_kib} kB\n"),
    )
    .unwrap();
}

fn run(proc_root: &Path, state: &Path, cores: &str, sub: &str, body: &str) -> Output {
    let mut c = Command::new(BIN)
        .arg(sub)
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", cores)
        .env("PARALLELGUARD_WAIT_BUDGET_MS", BUDGET_MS.to_string())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn pre(session: &str, tool: &str, id: &str) -> String {
    serde_json::json!({
        "session_id": session, "hook_event_name": "PreToolUse",
        "tool_name": tool, "tool_use_id": id, "tool_input": {"command": "true"},
    })
    .to_string()
}

fn post(session: &str, tool: &str, id: &str, status: &str, agent: &str) -> String {
    let mut resp = serde_json::json!({"status": status, "agentId": agent});
    if status == "async_launched" {
        resp["isAsync"] = true.into();
    }
    serde_json::json!({
        "session_id": session, "hook_event_name": "PostToolUse",
        "tool_name": tool, "tool_use_id": id, "tool_input": {}, "tool_response": resp,
    })
    .to_string()
}

fn deny_reason(o: &Output) -> Option<String> {
    let v: serde_json::Value =
        serde_json::from_str(String::from_utf8_lossy(&o.stdout).trim()).ok()?;
    if o.status.code() == Some(0) && v["hookSpecificOutput"]["permissionDecision"] == "deny" {
        Some(
            v["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap_or("")
                .to_string(),
        )
    } else {
        None
    }
}

fn is_allow(o: &Output) -> bool {
    o.status.code() == Some(0) && deny_reason(o).is_none()
}

fn gate(p: &Path, s: &Path, cores: &str, sess: &str, tool: &str, id: &str) -> Output {
    run(p, s, cores, "gate", &pre(sess, tool, id))
}

/// 余裕 1 枠（cores=4, MemAvailable 3GiB, PSI 0）の環境。
fn one_slot() -> (tempfile::TempDir, tempfile::TempDir) {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 3 * 1024 * 1024);
    (p, s)
}

const TOOLS: [&str; 6] = ["Bash", "Read", "Edit", "Agent", "Task", "mcp__x__y"];

#[test]

fn gate_allows_every_tool_when_idle() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 8 * 1024 * 1024);
    for (i, t) in TOOLS.iter().enumerate() {
        let o = gate(p.path(), s.path(), "8", "s1", t, &format!("id{i}"));
        assert!(is_allow(&o), "{t}: {:?}", o);
        assert!(String::from_utf8_lossy(&o.stderr).trim().is_empty() || o.status.code() == Some(0));
    }
}

fn assert_overload_denies(p: &Path, label: &str) {
    let s = tempfile::tempdir().unwrap();
    for (i, t) in TOOLS.iter().enumerate() {
        let t0 = Instant::now();
        let o = gate(p, s.path(), "8", "s1", t, &format!("id{i}"));
        let el = t0.elapsed();
        // 裁定 2026-12-22（pg-subagent-only R1）: 過負荷で止めるのは main の Agent / Task と subagent 内の
        // ツールだけ。この payload は main（agent_id なし）なので、Agent / Task 以外は deny ではなく allow
        // （旧期待値: 全ツール deny）。
        if !matches!(*t, "Agent" | "Task") {
            assert!(
                is_allow(&o),
                "{label}/{t}: main の Agent/Task 以外は負荷で止めない: {o:?}"
            );
            continue;
        }
        let r = deny_reason(&o).unwrap_or_else(|| panic!("{label}/{t}: deny でない: {o:?}"));
        assert!(r.contains("再試行"), "{label}/{t}: reason={r}");
        assert!(
            el < Duration::from_millis(BUDGET_MS) + Duration::from_secs(2),
            "{label}/{t}: {el:?}"
        );
    }
}

#[test]

fn gate_denies_every_tool_on_cpu_psi() {
    let p = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 70.0, 8 * 1024 * 1024);
    assert_overload_denies(p.path(), "cpu70");
}

#[test]

fn gate_denies_every_tool_on_low_memavailable() {
    let p = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 500_000);
    assert_overload_denies(p.path(), "mem500000");
}

#[test]

fn gate_denies_every_tool_when_pressure_file_missing() {
    let p = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 8 * 1024 * 1024);
    std::fs::remove_file(p.path().join("pressure/io")).unwrap();
    assert_overload_denies(p.path(), "missing-io");
}

#[test]

fn gate_denies_on_malformed_stdin() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 8 * 1024 * 1024);
    let o = run(p.path(), s.path(), "8", "gate", "{not json");
    assert!(deny_reason(&o).is_some(), "{o:?}");
}

#[test]

fn bash_is_not_counted() {
    let (p, s) = one_slot();
    for i in 0..10 {
        let o = gate(p.path(), s.path(), "4", "s1", "Bash", &format!("b{i}"));
        assert!(is_allow(&o), "bash #{i}: {o:?}");
    }
}

#[test]

fn subagent_admission_is_global_across_sessions() {
    let (p, s) = one_slot();
    assert!(is_allow(&gate(
        p.path(),
        s.path(),
        "4",
        "s1",
        "Agent",
        "t1"
    )));
    let o = gate(p.path(), s.path(), "4", "s2", "Agent", "t2");
    assert!(deny_reason(&o).is_some(), "2 本目は deny: {o:?}");
    let o = gate(p.path(), s.path(), "4", "s1", "Agent", "t2b");
    assert!(deny_reason(&o).is_some(), "同一 session でも deny: {o:?}");
}

#[test]

fn post_sync_frees_slot() {
    let (p, s) = one_slot();
    assert!(is_allow(&gate(
        p.path(),
        s.path(),
        "4",
        "s1",
        "Agent",
        "t1"
    )));
    assert!(deny_reason(&gate(p.path(), s.path(), "4", "s1", "Agent", "t2")).is_some());
    let o = run(
        p.path(),
        s.path(),
        "4",
        "post",
        &post("s1", "Agent", "t1", "completed", "a1"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(is_allow(&gate(
        p.path(),
        s.path(),
        "4",
        "s1",
        "Agent",
        "t3"
    )));
}

#[test]

fn background_survives_boundary_until_subagent_stop() {
    let (p, s) = one_slot();
    assert!(is_allow(&gate(
        p.path(),
        s.path(),
        "4",
        "s1",
        "Agent",
        "t1"
    )));
    let o = run(
        p.path(),
        s.path(),
        "4",
        "post",
        &post("s1", "Agent", "t1", "async_launched", "agent-x"),
    );
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(
        deny_reason(&gate(p.path(), s.path(), "4", "s1", "Agent", "t4")).is_some(),
        "bg は解放しない"
    );
    let b = serde_json::json!({"session_id": "s1", "hook_event_name": "Stop"}).to_string();
    let o = run(p.path(), s.path(), "4", "boundary", &b);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(
        deny_reason(&gate(p.path(), s.path(), "4", "s1", "Agent", "t4")).is_some(),
        "boundary は bg を消さない"
    );
    let st = serde_json::json!({"session_id": "s1", "hook_event_name": "SubagentStop", "agent_id": "agent-x"}).to_string();
    let o = run(p.path(), s.path(), "4", "subagent-stop", &st);
    assert_eq!(o.status.code(), Some(0), "{o:?}");
    assert!(is_allow(&gate(
        p.path(),
        s.path(),
        "4",
        "s1",
        "Agent",
        "t4"
    )));
}

#[test]

fn hooks_json_wiring() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let h = &v["hooks"];
    let entries = |ev: &str| -> Vec<(String, String)> {
        h[ev]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .flat_map(|e| {
                let m = e["matcher"].as_str().unwrap_or("").to_string();
                e["hooks"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .map(|x| (m.clone(), x["command"].as_str().unwrap_or("").to_string()))
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let ends = |c: &str, sub: &str| c.trim_end().ends_with(&format!("parallelguard {sub}"));
    let pre = entries("PreToolUse");
    assert!(
        pre.iter()
            .any(|(m, c)| (m.is_empty() || m == "*") && ends(c, "gate")),
        "PreToolUse 全ツール gate: {pre:?}"
    );
    let post = entries("PostToolUse");
    let pm: Vec<_> = post.iter().filter(|(_, c)| ends(c, "post")).collect();
    assert!(
        pm.iter().any(|(m, _)| m.split('|').any(|x| x == "Agent")
            && m.split('|').any(|x| x == "Task")
            && !m.split('|').any(|x| x == "Bash")),
        "PostToolUse Agent|Task post: {post:?}"
    );
    assert!(entries("SubagentStop")
        .iter()
        .any(|(_, c)| ends(c, "subagent-stop")));
    for ev in ["SessionStart", "UserPromptSubmit", "Stop"] {
        assert!(entries(ev).iter().any(|(_, c)| ends(c, "boundary")), "{ev}");
    }
    for ev in [
        "PreToolUse",
        "PostToolUse",
        "SessionStart",
        "UserPromptSubmit",
        "Stop",
        "SubagentStop",
    ] {
        for (_, c) in entries(ev) {
            for old in ["acquire", "release", "reset"] {
                assert!(!ends(&c, old), "{ev}: 旧 {old} が残存: {c}");
            }
        }
    }
}
