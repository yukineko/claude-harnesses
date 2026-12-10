//! pg-w3b 追加テスト（独立テスト作成者。実装者の自己検証ではない）2026-12-10。
//! claude 検知・SessionStart(空 STATE_DIR)・再開リトライ・引き継ぎ・pid 再利用・
//! build cgroup 欠落・stopped.json 保存失敗。実機の /proc・cgroup・HOME は触らない。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::monitor::*;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");
const HOT_PID: u32 = 4_000_100;
const PROTECTED_PID: u32 = 4_000_101;
const SELF_PID: u32 = 4_000_009;
const SMALL_PID: u32 = 4_000_103;

struct Reap(Child);
impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn put_psi(root: &Path, cpu: f64, mem: f64, io: f64) {
    let d = root.join("pressure");
    std::fs::create_dir_all(&d).unwrap();
    for (n, v) in [("cpu", cpu), ("memory", mem), ("io", io)] {
        std::fs::write(
            d.join(n),
            format!("some avg10={v:.2} avg60=0.00 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"),
        )
        .unwrap();
    }
}

fn put_pid(root: &Path, pid: u32, comm: &str, start: u64, io_bytes: u64) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("stat"),
        format!("{pid} ({comm}) S 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"),
    )
    .unwrap();
    std::fs::write(d.join("comm"), format!("{comm}\n")).unwrap();
    std::fs::write(
        d.join("io"),
        format!("rchar: 0\nwchar: 0\nsyscr: 0\nsyscw: 0\nread_bytes: {io_bytes}\nwrite_bytes: 0\ncancelled_write_bytes: 0\n"),
    )
    .unwrap();
}

struct Env {
    tmp: tempfile::TempDir,
    proc: PathBuf,
    build: PathBuf,
    state: PathBuf,
    notes: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_owned();
    let e = Env {
        proc: p.join("proc"),
        build: p.join("build"),
        state: p.join("state"),
        notes: p.join("notes"),
        tmp,
    };
    for d in [&e.proc, &e.build, &e.state, &e.notes] {
        std::fs::create_dir_all(d).unwrap();
    }
    put_psi(&e.proc, 5.0, 5.0, 5.0);
    std::fs::write(e.proc.join("vmstat"), "pswpin 100\npswpout 100\n").unwrap();
    e
}

fn cfg(e: &Env) -> MonitorConfig {
    MonitorConfig {
        proc_root: e.proc.clone(),
        build_root: e.build.clone(),
        state_dir: e.state.clone(),
        note_dir: e.notes.clone(),
        self_pid: SELF_PID,
        max_pid_targets: 3,
        max_stop_secs: 600,
        cooldown_secs: 300,
        sessions_dir: e.proc.join("no-sessions"),
        escalation: parallelguard::escalation::EscalationPolicy {
            high_at: 90.0,
            sustained_secs: 120,
            min_samples: 6,
        },
        term_grace_secs: 10,
    }
}

fn hot_tick(m: &mut Monitor, e: &Env, act: &mut dyn Actuator, now: u64, n: u64) -> TickReport {
    put_psi(&e.proc, 5.0, 5.0, 70.0);
    put_pid(&e.proc, HOT_PID, "cargo", 777, n * 1_000_000);
    put_pid(&e.proc, PROTECTED_PID, "claude", 888, n * 9_000_000);
    put_pid(&e.proc, SELF_PID, "parallelguard", 999, n * 9_000_000);
    put_pid(&e.proc, SMALL_PID, "rg", 555, n * 10);
    m.tick(now, act)
}

fn hot_pid_stopped() -> Stopped {
    Stopped::Pid {
        pid: HOT_PID,
        starttime: 777,
    }
}

/// resume を最初の `fail_first` 回失敗させる Actuator。
#[derive(Default)]
struct FlakyAct {
    stops: Vec<Stopped>,
    resume_calls: usize,
    resume_ok: Vec<Stopped>,
    fail_first: usize,
}
impl Actuator for FlakyAct {
    fn stop(&mut self, t: &Stopped) -> io::Result<()> {
        self.stops.push(t.clone());
        Ok(())
    }
    fn resume(&mut self, t: &Stopped) -> io::Result<()> {
        self.resume_calls += 1;
        if self.resume_calls <= self.fail_first {
            return Err(io::Error::other("injected resume failure"));
        }
        self.resume_ok.push(t.clone());
        Ok(())
    }
}

fn write_stopped(dir: &Path, items: &[Stopped]) {
    let mut s = StoppedSet::default();
    for i in items {
        s.push(i.clone());
    }
    s.save(dir).unwrap();
}

fn monitor_cmd(e: &Env, proc_root: &Path, build: &Path) -> Command {
    let mut c = Command::new(BIN);
    c.arg("monitor")
        .env("PARALLELGUARD_STATE_DIR", &e.state)
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_BUILD_CGROUP", build)
        .env("PARALLELGUARD_MONITOR_INTERVAL_MS", "100")
        .env("PARALLELGUARD_MONITOR_IDLE_EXIT_SECS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    c
}

fn events(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("events.jsonl")).unwrap_or_default()
}

// ------------------------------------------------ 2. claude 検知

#[test]
fn claude_present_matches_capitalized_comm() {
    let e = env();
    put_pid(&e.proc, 4_100_001, "Claude", 1, 0);
    assert!(claude_present(&e.proc), "comm `Claude` は在");
}

#[test]
fn claude_present_false_when_only_other_processes() {
    let e = env();
    put_pid(&e.proc, 4_100_002, "bash", 1, 0);
    assert!(!claude_present(&e.proc), "対照: claude 以外だけなら不在");
}

#[test]
fn claude_present_true_when_proc_unlistable() {
    let e = env();
    assert!(
        claude_present(&e.tmp.path().join("no-such-proc")),
        "/proc を列挙できない＝在（監視を止めない側）"
    );
}

#[test]
fn claude_present_true_when_stat_unreadable() {
    let e = env();
    // stat がディレクトリ＝読めない pid は claude でないと断定できない。
    std::fs::create_dir_all(e.proc.join("4100003").join("stat")).unwrap();
    assert!(claude_present(&e.proc));
}

fn alive_for(child: &mut Reap, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if child.0.try_wait().unwrap().is_some() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

#[test]
fn cli_exits_when_no_claude_control() {
    let e = env();
    put_pid(&e.proc, 4_100_004, "bash", 1, 0);
    let mut c = Reap(monitor_cmd(&e, &e.proc, &e.build).spawn().unwrap());
    assert!(!alive_for(&mut c, 8), "対照: claude 不在なら idle 終了する");
}

#[test]
fn cli_keeps_running_with_capitalized_claude() {
    let e = env();
    put_pid(&e.proc, 4_100_005, "Claude", 1, 0);
    let mut c = Reap(monitor_cmd(&e, &e.proc, &e.build).spawn().unwrap());
    assert!(alive_for(&mut c, 4), "comm `Claude` が居る間は終了しない");
}

#[test]
fn cli_keeps_running_when_proc_unlistable() {
    let e = env();
    let missing = e.tmp.path().join("no-such-proc");
    let mut c = Reap(monitor_cmd(&e, &missing, &e.build).spawn().unwrap());
    assert!(alive_for(&mut c, 4), "/proc 列挙不能は在扱い＝終了しない");
}

// ------------------------------------ 3. 空 STATE_DIR の SessionStart

#[test]
fn session_start_with_empty_state_dir_uses_home_default_and_launches_monitor() {
    use std::io::Write;
    let e = env();
    let home = e.tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut ch = Reap(
        Command::new(BIN)
            .arg("boundary")
            .env("PARALLELGUARD_STATE_DIR", "")
            .env("HOME", &home)
            .env("PARALLELGUARD_PROC_ROOT", &e.proc)
            .env("PARALLELGUARD_BUILD_CGROUP", &e.build)
            .env("PARALLELGUARD_MONITOR_INTERVAL_MS", "100")
            .env("PARALLELGUARD_MONITOR_IDLE_EXIT_SECS", "1")
            .env("PARALLELGUARD_SHIM_DIR", e.tmp.path().join("shim"))
            .env_remove("PARALLELGUARD_MONITOR")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    ch.0.stdin
        .take()
        .unwrap()
        .write_all(br#"{"hook_event_name":"SessionStart","session_id":"s-empty-sd"}"#)
        .unwrap();
    assert!(ch.0.wait().unwrap().success(), "観測 hook は exit 0");
    let def = home.join(".parallelguard").join("state");
    // 実挙動: 空文字は既定扱い → HOME 配下の既定 state dir で監視が起動される。
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !events(&def).contains("monitor: 起動 pid=") {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        events(&def).contains("monitor: 起動 pid="),
        "空 STATE_DIR は既定 dir（HOME 配下）で起動する: {:?}",
        events(&def)
    );
    // fake proc には claude が居ないので 1 秒 idle で終わり、ロックが解放される。
    let end = Instant::now() + Duration::from_secs(15);
    let mut released = false;
    while Instant::now() < end {
        if matches!(try_become_leader(&def), Determination::Known(Some(_))) {
            released = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        released,
        "起動した監視が idle 終了してロックを手放す（孤児なし）"
    );
}

// ------------------------------- 4. 再開失敗は毎 tick 再試行される

#[test]
fn failed_resume_is_retried_next_tick_and_succeeds() {
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FlakyAct {
        fail_first: 1,
        ..FlakyAct::default()
    };
    for i in 1..=3 {
        hot_tick(&mut m, &e, &mut act, i, i);
    }
    assert!(
        act.stops.contains(&hot_pid_stopped()),
        "前提: HOT が止まった"
    );
    let n_stopped = act.stops.len();
    put_psi(&e.proc, 5.0, 5.0, 5.0);
    let mut t = 3;
    // calm 3 連続で Resume → 1 回目は失敗。
    for _ in 0..3 {
        t += 1;
        m.tick(t, &mut act);
    }
    assert_eq!(act.resume_calls, n_stopped, "全件に 1 回ずつ試みる");
    assert_eq!(act.resume_ok.len(), n_stopped - 1, "1 件だけ失敗");
    assert!(!m.stopped_is_empty(), "失敗した再開は記録に残る");
    // 次 tick で失敗分だけ再試行され成功する。
    t += 1;
    let r = m.tick(t, &mut act);
    assert_eq!(
        act.resume_calls,
        n_stopped + 1,
        "再開失敗は次 tick で再試行される"
    );
    assert_eq!(act.resume_ok.len(), n_stopped);
    assert!(m.stopped_is_empty());
    assert_eq!(r.resumed.len(), 1);
}

#[test]
fn failed_forced_resume_is_retried_during_cooldown() {
    let e = env();
    let mut c = cfg(&e);
    c.max_stop_secs = 10;
    let mut m = Monitor::start(c).unwrap();
    let mut act = FlakyAct {
        fail_first: 1,
        ..FlakyAct::default()
    };
    for i in 1..=3 {
        hot_tick(&mut m, &e, &mut act, i, i);
    }
    let n_stopped = act.stops.len();
    assert!(n_stopped >= 1, "前提: 停止は stop_started=3");
    // 上限（3+10=13）で強制再開。1 回目は失敗。
    for (n, t) in (4..=12).enumerate() {
        hot_tick(&mut m, &e, &mut act, t, 4 + n as u64);
    }
    assert_eq!(act.resume_calls, 0, "上限前は再開しない");
    hot_tick(&mut m, &e, &mut act, 13, 20);
    assert_eq!(act.resume_calls, n_stopped);
    assert!(!m.stopped_is_empty(), "1 件は再開失敗で残る");
    // cooldown 中（IO は熱いまま）でも、失敗分は次 tick で再試行される。
    hot_tick(&mut m, &e, &mut act, 14, 21);
    assert_eq!(
        act.resume_calls,
        n_stopped + 1,
        "cooldown 中も失敗分を再試行する"
    );
    assert!(m.stopped_is_empty(), "再試行が成功して記録が空になる");
    // cooldown 中なので再停止はしない。
    for (n, t) in (15..=25).enumerate() {
        hot_tick(&mut m, &e, &mut act, t, 30 + n as u64);
    }
    assert_eq!(act.stops.len(), n_stopped, "cooldown 中は再停止しない");
}

// ----------------------------------------------------- 5. 引き継ぎ

#[test]
fn inherited_stopped_set_force_resumes_max_stop_secs_after_first_tick() {
    let e = env();
    put_pid(&e.proc, HOT_PID, "cargo", 777, 0);
    write_stopped(&e.state, &[hot_pid_stopped()]);
    let mut c = cfg(&e);
    c.max_stop_secs = 10;
    let mut m = Monitor::start(c).unwrap();
    assert!(!m.stopped_is_empty(), "前提: 引き継いだ");
    let mut act = FlakyAct::default();
    put_psi(&e.proc, 5.0, 5.0, 70.0); // 熱いまま（通常の再開は起きない）
    let t0 = 1_000_000;
    for dt in 0..10 {
        m.tick(t0 + dt, &mut act);
        assert_eq!(act.resume_calls, 0, "最初の tick から {dt}s では再開しない");
    }
    m.tick(t0 + 10, &mut act);
    assert_eq!(act.resume_calls, 1, "最初の tick から max_stop_secs で再開");
    assert!(m.stopped_is_empty());
}

// ----------------------------------------------- 6. pid 再利用

#[test]
fn reused_pid_with_changed_starttime_is_not_resumed() {
    let e = env();
    put_pid(&e.proc, HOT_PID, "other", 778, 0); // 記録は 777
    write_stopped(&e.state, &[hot_pid_stopped()]);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FlakyAct::default();
    put_psi(&e.proc, 5.0, 5.0, 5.0);
    for t in 1..=3 {
        m.tick(t, &mut act);
    }
    assert_eq!(
        act.resume_calls, 0,
        "starttime 不一致の pid に SIGCONT しない"
    );
    assert!(m.stopped_is_empty(), "gone として記録から除く");
    assert_eq!(
        std::fs::read_to_string(e.state.join("stopped.json"))
            .unwrap()
            .trim(),
        "[]"
    );
}

#[test]
fn matching_starttime_pid_is_resumed_control() {
    let e = env();
    put_pid(&e.proc, HOT_PID, "cargo", 777, 0);
    write_stopped(&e.state, &[hot_pid_stopped()]);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FlakyAct::default();
    put_psi(&e.proc, 5.0, 5.0, 5.0);
    for t in 1..=3 {
        m.tick(t, &mut act);
    }
    assert_eq!(act.resume_ok, vec![hot_pid_stopped()], "対照: 一致なら再開");
}

// ------------------------------------- 7. build cgroup dir が無い

#[test]
fn missing_build_cgroup_records_error_without_panic() {
    let e = env();
    let mut c = cfg(&e);
    c.build_root = e.tmp.path().join("no-such-build-cgroup");
    let mut m = Monitor::start(c).unwrap();
    let mut act = FlakyAct::default();
    for t in 1..=3 {
        let r = m.tick(t, &mut act);
        assert!(
            r.errors.iter().any(|x| x.contains("no-such-build-cgroup")),
            "欠落は errors に記録される: {:?}",
            r.errors
        );
    }
    assert!(act.stops.is_empty());
}

#[test]
fn missing_build_cgroup_does_not_flood_events_log() {
    let e = env();
    put_pid(&e.proc, 4_100_010, "claude", 1, 0); // 終了させない
    let missing = e.tmp.path().join("no-such-build-cgroup");
    let mut c = Reap(monitor_cmd(&e, &e.proc, &missing).spawn().unwrap());
    assert!(alive_for(&mut c, 3), "約 30 tick 回る");
    drop(c);
    let n = events(&e.state)
        .lines()
        .filter(|l| l.contains("monitor: error:"))
        .count();
    assert!(n >= 1, "エラーは events に残る");
    assert!(n <= 2, "同じエラーが tick ごとに増えない: {n} 行");
}

// ------------------------------- 8. stopped.json 保存失敗なら止めない

struct RestorePerm(PathBuf);
impl Drop for RestorePerm {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

#[test]
fn save_failure_means_stop_is_never_called() {
    use std::os::unix::fs::PermissionsExt;
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let _g = RestorePerm(e.state.clone());
    std::fs::set_permissions(&e.state, std::fs::Permissions::from_mode(0o555)).unwrap();
    // root だと読み取り専用でも書けてしまい、テストが空振りする。書けないことを前提として確認する。
    assert!(
        std::fs::write(e.state.join("probe"), b"x").is_err(),
        "前提: state dir に書けない（root では実行不可）"
    );
    let mut act = FlakyAct::default();
    let mut saw_save_error = false;
    for i in 1..=6 {
        let r = hot_tick(&mut m, &e, &mut act, i, i);
        saw_save_error |= r.errors.iter().any(|x| x.contains("保存できない"));
    }
    assert!(act.stops.is_empty(), "記録できないなら一度も止めない");
    assert!(saw_save_error, "保存失敗は errors に残る");
    assert!(m.stopped_is_empty());
}
