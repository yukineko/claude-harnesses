#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! User requirement (2026-12-11): on macOS parallelguard must actually MEASURE cpu / memory /
//! disk load. Before 0.1.51 every sample there was "cannot measure" (no `/proc/pressure`) and
//! every PreToolUse call was refused with 「PSI cpu を測定できない」 -- the whole session was
//! blocked. Turning the gate off on macOS is NOT an acceptable fix.
//!
//! Path: the real binary (CARGO_BIN_EXE_parallelguard), run with the exact PreToolUse
//! subcommand taken from `hooks/hooks.json`, isolated HOME / state dir, every child bounded.
//! Observable surface for the measurements: `parallelguard status` prints
//! `load: cpu=.. memory=.. io=.. MemAvailable(KiB)=..` with `UNKNOWN(測定不能)` for an
//! unmeasured value; "disk" is the `io` field.
//!
//! The macOS tests run against the real host (no PARALLELGUARD_PROC_ROOT) and assume the
//! machine is idle enough: they are the observation, not a stub. The controls (un-ignored,
//! all platforms) use a fake proc root and pass today.
//!
//! DOES NOT PROVE: which macOS API the implementation uses; behaviour on a genuinely
//! overloaded Mac (covered by the control through the fake proc root only).

#[path = "../../blastguard/tests/support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Dir {
        let d = PathBuf::from("/tmp").join(format!("pg-macos-red-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("home")).unwrap();
        std::fs::create_dir_all(d.join("state")).unwrap();
        Dir(d)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The subcommand of the PreToolUse command in hooks/hooks.json (`.../bin/parallelguard gate`).
fn pretooluse_args() -> Vec<String> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
    let cmd = v["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_string();
    let mut it = cmd.split_whitespace();
    let launcher = it.next().unwrap();
    assert!(
        launcher.ends_with("/bin/parallelguard"),
        "unexpected launcher: {cmd}"
    );
    it.map(str::to_string).collect()
}

fn base(d: &Dir, args: &[String]) -> Command {
    let mut c = Command::new(BIN);
    c.args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", d.0.join("home"))
        .env("PARALLELGUARD_STATE_DIR", d.0.join("state"))
        .env("PARALLELGUARD_WAIT_BUDGET_MS", "500")
        .env("PARALLELGUARD_MONITOR", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    c
}

fn bash_payload() -> String {
    // 裁定 2026-12-22（pg-subagent-only R1/R4）: 負荷で止まるのは main の Agent / Task と subagent 内の
    // ツールだけ。「過負荷で Bash が止まる」観測を保つため、payload を subagent 内の呼び出し
    // （agent_id あり）に改めた（旧: main の Bash。main の Bash は負荷で止まらなくなった）。
    serde_json::json!({
        "session_id": "pg-macos-red-20261211", "hook_event_name": "PreToolUse",
        "tool_name": "Bash", "tool_use_id": "t1", "tool_input": {"command": "true"},
        "agent_id": "agent-pg-macos", "agent_type": "general-purpose",
    })
    .to_string()
}

fn blocked(o: &Output) -> bool {
    if o.status.code() != Some(0) {
        return true;
    }
    serde_json::from_str::<serde_json::Value>(String::from_utf8_lossy(&o.stdout).trim())
        .map(|v| v["hookSpecificOutput"]["permissionDecision"] == "deny")
        .unwrap_or(false)
}

fn show(o: &Output) -> String {
    format!(
        "code={:?} stdout={} stderr={}",
        o.status.code(),
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

fn status_load_line(d: &Dir) -> String {
    let mut c = base(d, &["status".to_string()]);
    let o = bounded::run_bounded(&mut c, b"", bounded::HOOK_DEADLINE);
    let s = String::from_utf8_lossy(&o.stdout).into_owned();
    s.lines()
        .find(|l| l.starts_with("load:"))
        .unwrap_or_else(|| panic!("no `load:` line in status output: {}", show(&o)))
        .to_string()
}

fn field<'a>(line: &'a str, key: &str) -> &'a str {
    let start = line.find(&format!("{key}=")).unwrap() + key.len() + 1;
    line[start..].split_whitespace().next().unwrap()
}

// ---- macOS REDs: one per family -------------------------------------------------------

#[cfg(target_os = "macos")]
#[test]
fn macos_idle_machine_ordinary_bash_call_is_not_blocked() {
    let d = Dir::new("idle");
    let mut c = base(&d, &pretooluse_args());
    let o = bounded::run_bounded(&mut c, bash_payload().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        !blocked(&o),
        "an ordinary Bash call was blocked on an idle Mac: {}",
        show(&o)
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_cpu_load_is_measured() {
    let d = Dir::new("cpu");
    let l = status_load_line(&d);
    assert!(
        !field(&l, "cpu").starts_with("UNKNOWN"),
        "cpu unmeasured: {l}"
    );
    assert!(
        field(&l, "cpu").parse::<f64>().is_ok(),
        "cpu not a number: {l}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_memory_load_is_measured() {
    let d = Dir::new("mem");
    let l = status_load_line(&d);
    assert!(
        !field(&l, "memory").starts_with("UNKNOWN"),
        "memory pressure unmeasured: {l}"
    );
    let avail = field(&l, "MemAvailable(KiB)");
    assert!(
        avail.parse::<u64>().map(|k| k > 0).unwrap_or(false),
        "MemAvailable not a positive number: {l}"
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_disk_load_is_measured() {
    let d = Dir::new("disk");
    let l = status_load_line(&d);
    assert!(
        !field(&l, "io").starts_with("UNKNOWN"),
        "disk io unmeasured: {l}"
    );
    assert!(
        field(&l, "io").parse::<f64>().is_ok(),
        "io not a number: {l}"
    );
}

// ---- controls: pass today, must keep passing (fake proc root, any platform) -----------

fn psi(v: f64) -> String {
    format!("some avg10={v:.2} avg60=0.00 avg300=0.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n")
}

fn fake_proc(dir: &Path, cpu: Option<f64>, mem_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    if let Some(c) = cpu {
        std::fs::write(dir.join("pressure/cpu"), psi(c)).unwrap();
    }
    std::fs::write(dir.join("pressure/memory"), psi(0.0)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(0.0)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal: 16000000 kB\nMemAvailable: {mem_kib} kB\n"),
    )
    .unwrap();
}

fn gate_with_proc(d: &Dir, proc_root: &Path) -> Output {
    let mut c = base(d, &pretooluse_args());
    c.env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_CORES", "8");
    bounded::run_bounded(&mut c, bash_payload().as_bytes(), bounded::HOOK_DEADLINE)
}

#[test]
fn control_idle_fake_proc_is_not_blocked() {
    let d = Dir::new("c_idle");
    let p = d.0.join("proc");
    fake_proc(&p, Some(0.0), 8_000_000);
    let o = gate_with_proc(&d, &p);
    assert!(!blocked(&o), "idle fake proc must allow: {}", show(&o));
}

#[test]
fn control_high_load_still_blocks() {
    let d = Dir::new("c_hot");
    let p = d.0.join("proc");
    fake_proc(&p, Some(95.0), 8_000_000);
    let o = gate_with_proc(&d, &p);
    assert!(blocked(&o), "cpu psi 95 must block: {}", show(&o));
}

#[test]
fn control_low_memory_still_blocks() {
    let d = Dir::new("c_lowmem");
    let p = d.0.join("proc");
    fake_proc(&p, Some(0.0), 1_000);
    let o = gate_with_proc(&d, &p);
    assert!(
        blocked(&o),
        "MemAvailable 1000 KiB must block: {}",
        show(&o)
    );
}

#[test]
fn control_truly_unmeasurable_is_still_restrictive() {
    let d = Dir::new("c_unmeasured");
    let p = d.0.join("proc");
    fake_proc(&p, None, 8_000_000); // pressure/cpu missing: the measurement truly fails
    let o = gate_with_proc(&d, &p);
    assert!(
        blocked(&o),
        "an unmeasurable cpu must stay a block: {}",
        show(&o)
    );
}
