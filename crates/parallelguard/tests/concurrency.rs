//! Process-level checks of the `gate` / `status` entry points and the launcher.
//!
//! (The per-session Bash/subagent pool and its concurrency race tests were
//! removed by user ruling 2026-12-10, `parallelguard-load-redesign`. Ledger
//! races are covered by `tests/subagent_ledger.rs`; hook wiring by
//! `tests/pg_wire_red_20261210.rs`.)

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");

fn fake_proc(dir: &Path, cpu: f64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    let psi = format!("some avg10={cpu:.2} avg60=0.00 avg300=0.00 total=1\n");
    for f in ["cpu", "memory", "io"] {
        std::fs::write(dir.join("pressure").join(f), &psi).unwrap();
    }
    std::fs::write(
        dir.join("meminfo"),
        "MemTotal:       8000000 kB\nMemAvailable:    8000000 kB\n",
    )
    .unwrap();
}

fn is_deny(stdout: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(stdout.trim())
        .ok()
        .is_some_and(|v| v["hookSpecificOutput"]["permissionDecision"] == "deny")
}

#[test]
fn a_broken_stdout_pipe_on_deny_still_blocks_via_exit_2() {
    // CA-parallelguard-03: only a Deny writes to stdout, so a broken pipe on
    // exactly that branch needs the barrier. When stdout cannot carry the deny
    // JSON, exit 0 would read as an ALLOW; the gate must exit 2 with the
    // reason on stderr instead.
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 90.0);
    let mut child = Command::new(BIN)
        .arg("gate")
        .env("PARALLELGUARD_PROC_ROOT", p.path())
        .env("PARALLELGUARD_STATE_DIR", s.path())
        .env("PARALLELGUARD_CORES", "8")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take().expect("stdout was piped"));
    let mut stdin = child.stdin.take().expect("stdin was piped");
    // 裁定 2026-12-22（pg-subagent-only R1/R4）: 過負荷で deny されるのは main の Agent / Task と subagent
    // 内のツールだけ。deny を観測するため payload を subagent 内の Bash（agent_id あり）に改めた。
    let body = serde_json::json!({
        "session_id": "s", "hook_event_name": "PreToolUse",
        "tool_name": "Bash", "tool_use_id": "t", "tool_input": {"command": "true"},
        "agent_id": "agent-c", "agent_type": "general-purpose",
    })
    .to_string();
    stdin.write_all(body.as_bytes()).unwrap();
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    assert_eq!(out.status.code(), Some(2), "stderr: {stderr}");
    assert!(
        !stderr.trim().is_empty(),
        "exit-2 block must carry a reason"
    );
}

#[test]
fn status_shows_load_and_ledger_count_and_is_never_silently_empty() {
    let p = tempfile::tempdir().unwrap();
    let s = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 12.5);
    let out = Command::new(BIN)
        .arg("status")
        .env("PARALLELGUARD_PROC_ROOT", p.path())
        .env("PARALLELGUARD_STATE_DIR", s.path())
        .env("PARALLELGUARD_CORES", "8")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0));
    assert!(text.contains("cpu=12.5"), "{text}");
    assert!(text.contains("subagents live: 0"), "{text}");
}

#[test]
fn status_reports_unmeasurable_load_as_unknown_not_zero() {
    let p = tempfile::tempdir().unwrap(); // empty fake /proc: nothing measurable
    let s = tempfile::tempdir().unwrap();
    let out = Command::new(BIN)
        .arg("status")
        .env("PARALLELGUARD_PROC_ROOT", p.path())
        .env("PARALLELGUARD_STATE_DIR", s.path())
        .env("PARALLELGUARD_CORES", "8")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("UNKNOWN"), "{text}");
}

#[test]
fn the_launcher_denies_when_no_binary_is_bundled() {
    // The dark-failure path: a launcher that exits 0 with no stdout is an
    // allow. Mirrors crates/stuckguard/tests/launcher_missing_binary.rs.
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("bin")
        .join("parallelguard");
    let dir = tempfile::tempdir().unwrap();
    let alone = dir.path().join("parallelguard");
    std::fs::copy(&launcher, &alone).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&alone, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let out = Command::new("sh").arg(&alone).arg("gate").output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        is_deny(&stdout),
        "a missing platform binary must deny, not fall through silently: {stdout}"
    );
    assert_eq!(out.status.code(), Some(0));

    for sub in ["post", "subagent-stop", "boundary"] {
        let out = Command::new("sh").arg(&alone).arg(sub).output().unwrap();
        assert_eq!(out.status.code(), Some(0), "{sub} must exit 0");
        assert!(
            String::from_utf8_lossy(&out.stdout).trim().is_empty(),
            "{sub} has no permission channel and must print nothing"
        );
    }

    let out = Command::new("sh")
        .arg(&alone)
        .arg("status")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(1),
        "an operator command that printed nothing must not report success"
    );
}
