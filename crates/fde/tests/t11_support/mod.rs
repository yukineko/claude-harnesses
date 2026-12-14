// Integration-test support: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! fde-t11 R1（smoke 要件）のテストが共有する fixture（独立したテスト作者が書く。CLAUDE.md §2(a)）。
//!
//! R2/R3 担当も使うので、R1 用の名前には `smoke` を含めて衝突を避ける。
//!
//! - fde は bounded に起動する（stdout/stderr は pipe ではなくファイル。裏のプロセスが pipe を
//!   握っても、テスト側が待たされない。上限を超えたら fde を kill して「超過」を観測する）。
//! - 目印（`fde-t11-<固有>`）は CMD の argv0 に置く。fde 戻り後にホスト全体を走査して数える
//!   （Linux は /proc/*/cmdline、それ以外は `ps`）。PID 名前空間の内側の PID は使わない。
//! - 後片付け: `SmokeFx` の Drop が、目印を持つプロセスを必ず kill する。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::common::{code, fde_bin, show, TempPlace, TempRepo, SESSION_ID_VAR, TEST_SESSION_ID};

/// 時間の assert の上限（余裕を持たせる）。
pub const SMOKE_QUICK: Duration = Duration::from_secs(15);
/// fde がこれ以上戻らなければ、テストは fde を kill して失敗にする。
pub const SMOKE_WATCHDOG: Duration = Duration::from_secs(60);

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// テストごとに固有の目印。
pub fn smoke_marker() -> String {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("fde-t11-{}-{t}-{n}", std::process::id())
}

/// 目印を argv0 に持つプロセスの PID を全部返す（ホスト全体の走査）。
pub fn smoke_marker_pids(marker: &str) -> Vec<u32> {
    let mut v = Vec::new();
    #[cfg(target_os = "linux")]
    {
        for e in fs::read_dir("/proc").unwrap().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Ok(raw) = fs::read(e.path().join("cmdline")) else {
                continue;
            };
            let argv0 = raw.split(|b| *b == 0).next().unwrap_or(&[]);
            if argv0 == marker.as_bytes() {
                v.push(pid);
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let out = Command::new("ps")
            .args(["-axww", "-o", "pid=,command="])
            .output()
            .unwrap();
        for l in String::from_utf8_lossy(&out.stdout).lines() {
            let l = l.trim_start();
            if let Some((pid, rest)) = l.split_once(' ') {
                if rest.trim_start().split(' ').next() == Some(marker) {
                    if let Ok(p) = pid.parse() {
                        v.push(p);
                    }
                }
            }
        }
    }
    v
}

/// 目印を持つプロセスを kill する。
pub fn smoke_kill_marker(marker: &str) {
    for p in smoke_marker_pids(marker) {
        let _ = Command::new("kill")
            .args(["-KILL", &p.to_string()])
            .status();
    }
}

/// bounded に走らせた fde の結果。
pub struct Bounded {
    pub out: Output,
    pub elapsed: Duration,
    /// watchdog で kill した（= fde が戻らなかった）。
    pub timed_out: bool,
}

/// R1 だけの spec（`extra` は R1 の中に入れる行をそのまま書く）。
pub fn smoke_spec(extra: &str) -> String {
    format!(
        "[spec]\nid = \"t11smoke\"\ntitle = \"fixture t11 smoke\"\n\n[[requirement]]\nid = \"R1\"\nstatement = \"the app starts\"\n{extra}\nacceptance = [\"observable for R1\"]\n"
    )
}

pub struct SmokeFx {
    pub repo: TempRepo,
    pub state: TempPlace,
    pub spec_dir: TempPlace,
    pub spec: PathBuf,
    /// target の外の作業場所（flag ファイル用。bwrap では読めるだけ）。
    pub work: TempPlace,
    markers: std::cell::RefCell<Vec<String>>,
}

impl SmokeFx {
    /// 登録も批准もしない（begin の検査用）。
    pub fn unregistered(spec_text: &str) -> SmokeFx {
        let repo = TempRepo::new();
        let state = TempPlace::new("fde-t11-state-");
        let spec_dir = TempPlace::new("fde-t11-spec-");
        let work = TempPlace::new("fde-t11-work-");
        let spec = spec_dir.path.join("spec.toml");
        fs::write(&spec, spec_text).unwrap();
        SmokeFx {
            repo,
            state,
            spec_dir,
            spec,
            work,
            markers: Default::default(),
        }
    }

    /// begin + ratify まで済ませる（どちらも exit 0 を assert）。
    pub fn ratified(spec_text: &str) -> SmokeFx {
        let fx = SmokeFx::unregistered(spec_text);
        let b = fx.begin();
        assert_eq!(code(&b), Some(0), "begin: {}", show(&b));
        let r = fx.run(&["ratify", "--spec", fx.spec.to_str().unwrap()]);
        assert_eq!(code(&r), Some(0), "ratify: {}", show(&r));
        let s = fx.run(&["status"]);
        assert_eq!(code(&s), Some(0), "ratified: {}", show(&s));
        fx
    }

    pub fn root(&self) -> &Path {
        &self.repo.root
    }

    pub fn begin(&self) -> Output {
        self.run(&["begin", "--spec", self.spec.to_str().unwrap()])
    }

    fn base_command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(fde_bin());
        c.current_dir(self.root())
            .args(args)
            .env("FDE_STATE_DIR", &self.state.path)
            .env(SESSION_ID_VAR, TEST_SESSION_ID);
        for v in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(v);
        }
        c
    }

    /// 戻りを待つだけの普通の実行（CMD を走らせない呼び出し用）。
    pub fn run(&self, args: &[&str]) -> Output {
        self.base_command(args).output().expect("spawn")
    }

    /// `evidence <kind> --req R1 --cmd <cmd>` を bounded に走らせる。
    /// stdout/stderr はファイルに向ける（裏のプロセスが握っても `wait` は戻る）。
    pub fn smoke_evidence(&self, kind: &str, cmd: &str, limit: Duration) -> Bounded {
        let so = self.work.path.join("run-stdout");
        let se = self.work.path.join("run-stderr");
        let mut c = self.base_command(&["evidence", kind, "--req", "R1", "--cmd", cmd]);
        c.stdin(Stdio::null())
            .stdout(fs::File::create(&so).unwrap())
            .stderr(fs::File::create(&se).unwrap());
        let start = Instant::now();
        let mut child = c.spawn().expect("spawn");
        let mut timed_out = false;
        let status = loop {
            if let Some(s) = child.try_wait().unwrap() {
                break s;
            }
            if start.elapsed() > limit {
                timed_out = true;
                let _ = child.kill();
                break child.wait().unwrap();
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let elapsed = start.elapsed();
        Bounded {
            out: Output {
                status,
                stdout: fs::read(&so).unwrap_or_default(),
                stderr: fs::read(&se).unwrap_or_default(),
            },
            elapsed,
            timed_out,
        }
    }

    /// 後片付けに登録した目印を返す（Drop で必ず kill する）。
    pub fn smoke_new_marker(&self) -> String {
        let m = smoke_marker();
        self.markers.borrow_mut().push(m.clone());
        m
    }

    /// 台帳に記録された evidence の件数。
    pub fn smoke_records(&self) -> usize {
        for (p, bytes) in crate::common::snapshot_files(&self.state.path) {
            if p.file_name().is_some_and(|n| n == "evidence.json") {
                let v: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                return v["records"].as_array().map(|a| a.len()).unwrap_or(0);
            }
        }
        0
    }

    pub fn smoke_flag(&self) -> PathBuf {
        self.work.path.join("flag")
    }

    /// `<body>` の後の改行で `test -f <flag>`: flag が無ければ非 0、あれば 0。RED と GREEN で同じ文字列。
    pub fn smoke_flag_cmd(&self, body: &str) -> String {
        format!("{body}\ntest -f {}", self.smoke_flag().display())
    }
}

impl Drop for SmokeFx {
    fn drop(&mut self) {
        for m in self.markers.borrow().iter() {
            smoke_kill_marker(m);
        }
    }
}

/// 裏に目印のプロセスを残す CMD の断片（stdout・stderr は /dev/null）。
/// `/bin/sh` は dash で `exec -a` が無いので、内側は bash を使う。
pub fn smoke_leave_plain(marker: &str) -> String {
    format!("bash -c 'exec -a {marker} sleep 1000' > /dev/null 2>&1 &")
}

/// `setsid` で別セッションに逃がして目印のプロセスを残す断片。
pub fn smoke_leave_setsid(marker: &str) -> String {
    format!("setsid bash -c 'exec -a {marker} sleep 1000' > /dev/null 2>&1 &")
}
