//! pgconfig テスト共有ヘルパ（実バイナリ + fake /proc + 一時 config）。
//! 実在の HOME / ~/.parallelguard には一切触れない（HOME・state・config は全て一時ディレクトリ）。

#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

pub const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
pub const KIB_PER_GIB: u64 = 1024 * 1024;
pub const SESSION: &str = "pgconfig-test-session";

pub fn psi_text(v: f64) -> String {
    format!(
        "some avg10={v:.2} avg60=0.00 avg300=0.00 total=1\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n"
    )
}

/// fake /proc に cpu/memory/io の PSI と MemAvailable を書く。
pub fn write_proc(dir: &Path, cpu: f64, mem: f64, io: f64, avail_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi_text(cpu)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi_text(mem)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi_text(io)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal:       64000000 kB\nMemAvailable:    {avail_kib} kB\n"),
    )
    .unwrap();
}

pub struct Fx {
    pub tmp: tempfile::TempDir,
    pub proc: PathBuf,
    pub state: PathBuf,
    pub home: PathBuf,
    pub cfg: PathBuf,
    pub cores: String,
    pub budget_ms: u64,
}

impl Fx {
    /// 余裕あり（PSI 0・MemAvailable 8GiB・cores 8）の環境。config ファイルはまだ無い。
    pub fn new() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().to_path_buf();
        let fx = Fx {
            proc: p.join("proc"),
            state: p.join("state"),
            home: p.join("home"),
            cfg: p.join("cfgdir").join("config.toml"),
            cores: "8".to_string(),
            budget_ms: 300,
            tmp,
        };
        for d in [&fx.state, &fx.home, fx.cfg.parent().unwrap()] {
            std::fs::create_dir_all(d).unwrap();
        }
        write_proc(&fx.proc, 0.0, 0.0, 0.0, 8 * KIB_PER_GIB);
        fx
    }

    pub fn proc(&self, cpu: f64, mem: f64, io: f64, avail_kib: u64) {
        write_proc(&self.proc, cpu, mem, io, avail_kib);
    }

    pub fn write_cfg(&self, text: &str) {
        std::fs::write(&self.cfg, text).unwrap();
    }

    pub fn cfg_text(&self) -> Option<String> {
        std::fs::read_to_string(&self.cfg).ok()
    }

    pub fn history_path(&self) -> PathBuf {
        self.cfg.parent().unwrap().join("config-history.jsonl")
    }

    pub fn history_lines(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.history_path())
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn base(&self, sub: &[&str]) -> Command {
        let mut c = Command::new(BIN);
        c.args(sub)
            .env("HOME", &self.home)
            .env("PARALLELGUARD_CONFIG", &self.cfg)
            .env("PARALLELGUARD_PROC_ROOT", &self.proc)
            .env("PARALLELGUARD_STATE_DIR", &self.state)
            .env("PARALLELGUARD_CORES", &self.cores)
            .env("PARALLELGUARD_WAIT_BUDGET_MS", self.budget_ms.to_string())
            .env("PARALLELGUARD_MONITOR", "off")
            .env("CLAUDE_CODE_SESSION_ID", SESSION)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        c
    }

    pub fn run(&self, sub: &[&str], stdin: &str) -> Output {
        let mut ch = self.base(sub).spawn().unwrap();
        // 子が先に終了して stdin が閉じていても失敗にしない。
        let _ = ch.stdin.take().unwrap().write_all(stdin.as_bytes());
        ch.wait_with_output().unwrap()
    }

    /// `parallelguard config <args...>`
    pub fn config(&self, args: &[&str]) -> Output {
        let mut v = vec!["config"];
        v.extend_from_slice(args);
        self.run(&v, "")
    }

    pub fn status(&self) -> Output {
        self.run(&["status"], "")
    }

    /// PreToolUse payload（任意の tool_input）を gate に渡す。
    pub fn gate_tool(&self, tool: &str, input: serde_json::Value) -> Output {
        // 裁定 2026-12-22（pg-subagent-only R1/R4）: 負荷で deny されるのは main の Agent / Task と subagent
        // 内のツールだけ。閾値・config の観測（過負荷で deny / 閾値未満で allow）を保つため、payload は
        // subagent 内の呼び出し（agent_id あり）にした（旧: main の呼び出し。main の Bash は負荷で止まらない）。
        let payload = serde_json::json!({
            "session_id": SESSION, "hook_event_name": "PreToolUse",
            "tool_name": tool, "tool_use_id": "t1", "tool_input": input,
            "agent_id": "agent-pgconfig", "agent_type": "general-purpose",
        })
        .to_string();
        self.run(&["gate"], &payload)
    }

    pub fn gate_bash(&self, command: &str) -> Output {
        self.gate_tool("Bash", serde_json::json!({ "command": command }))
    }

    /// 既存テストと同じ形（Bash `true`）の gate 呼び出し。
    pub fn gate(&self) -> Output {
        self.gate_bash("true")
    }
}

pub fn deny_reason(o: &Output) -> Option<String> {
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

pub fn is_allow(o: &Output) -> bool {
    o.status.code() == Some(0) && deny_reason(o).is_none()
}

pub fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

pub fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// gate バイナリの絶対パス（canonicalize 済み。current_exe canonicalize と同一ファイル）。
pub fn gate_exe() -> String {
    std::fs::canonicalize(BIN)
        .unwrap()
        .to_string_lossy()
        .into_owned()
}

/// 9 キーと既定値（現行定数）。
pub const KEYS: [&str; 9] = [
    "psi_deny_at",
    "mem_available_min_kib",
    "cores_per_agent",
    "kib_per_agent",
    "low_load_psi_below",
    "low_load_mem_available_min_kib",
    "trigger_io",
    "calm_below",
    "consecutive",
];
pub const DEFAULTS: [f64; 9] = [
    60.0, 1048576.0, 4.0, 2097152.0, 20.0, 4194304.0, 60.0, 20.0, 3.0,
];
/// A2 の許容範囲（min, max）。
pub const RANGES: [(f64, f64); 9] = [
    (25.0, 80.0),
    (524288.0, 16777216.0),
    (2.0, 16.0),
    (1048576.0, 16777216.0),
    (1.0, 50.0),
    (2097152.0, 67108864.0),
    (25.0, 80.0),
    (1.0, 50.0),
    (1.0, 20.0),
];

/// 識別子境界つきでキー名を探す（`mem_available_min_kib` が
/// `low_load_mem_available_min_kib` に誤一致しないように）。
pub fn key_pos(line: &str, key: &str) -> Option<usize> {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut from = 0;
    while let Some(i) = line[from..].find(key) {
        let s = from + i;
        let e = s + key.len();
        let before_ok = line[..s].chars().next_back().is_none_or(|c| !ident(c));
        let after_ok = line[e..].chars().next().is_none_or(|c| !ident(c));
        if before_ok && after_ok {
            return Some(s);
        }
        from = s + 1;
    }
    None
}

/// show 出力から、キーの行（`LOOSENED <key>` の注記ではなく値の行）を返す。
pub fn key_line<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().find(|l| key_pos(l, key).is_some())
}
