//! pg-w3b: 監視プロセスの実 Actuator・1 tick 監視ループ・CLI・SessionStart 起動の RED テスト
//! （独立テスト作成者が書いた。実装者の自己検証ではない）。ユーザー裁定 2026-12-10。
//! kill escalation（SIGKILL 等）は対象外（W3c）。
//!
//! 全テストは `#[ignore]` で RED を保持する（実装者が GREEN にして ignore を外す）。
//! 子プロセスは必ず Drop ガードで kill+wait する（孤児を残さない）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use harness_core::verdict::Determination;
use parallelguard::monitor::*;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");

// ------------------------------------------------------------ 共通ヘルパ

/// Drop で必ず kill+wait する子プロセスガード。
struct Reap(Child);
impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_sleep() -> Reap {
    Reap(
        Command::new("sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

/// `/proc/<pid>/stat` の state（')' 直後の 1 文字）。
fn proc_state(pid: u32) -> Option<char> {
    let t = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    t[t.rfind(')')? + 1..].trim_start().chars().next()
}

fn wait_state(pid: u32, want_t: bool, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Some(s) = proc_state(pid) {
            if (s == 'T') == want_t {
                return true;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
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

fn put_vmstat(root: &Path, pswpin: u64, pswpout: u64) {
    std::fs::create_dir_all(root).unwrap();
    std::fs::write(
        root.join("vmstat"),
        format!("nr_free_pages 1\npswpin {pswpin}\npswpout {pswpout}\n"),
    )
    .unwrap();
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

fn put_scope(build: &Path, name: &str, frozen: bool) -> PathBuf {
    let d = build.join(name);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("cgroup.freeze"), if frozen { "1\n" } else { "0\n" }).unwrap();
    d
}

fn freeze_val(scope: &Path) -> String {
    std::fs::read_to_string(scope.join("cgroup.freeze"))
        .unwrap()
        .trim()
        .to_owned()
}

/// 記録用の偽 Actuator。stop のたびに stopped.json の中身を snapshot する。
#[derive(Default)]
struct FakeAct {
    stops: Vec<Stopped>,
    resumes: Vec<Stopped>,
    state_dir: Option<PathBuf>,
    snapshots: Vec<String>,
}
impl Actuator for FakeAct {
    fn stop(&mut self, t: &Stopped) -> io::Result<()> {
        if let Some(sd) = &self.state_dir {
            self.snapshots
                .push(std::fs::read_to_string(sd.join("stopped.json")).unwrap_or_default());
        }
        self.stops.push(t.clone());
        Ok(())
    }
    fn resume(&mut self, t: &Stopped) -> io::Result<()> {
        self.resumes.push(t.clone());
        Ok(())
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    proc: PathBuf,
    build: PathBuf,
    state: PathBuf,
    notes: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    let e = Env {
        proc: p.join("proc"),
        build: p.join("build"),
        state: p.join("state"),
        notes: p.join("notes"),
        _tmp: tmp,
    };
    for d in [&e.proc, &e.build, &e.state, &e.notes] {
        std::fs::create_dir_all(d).unwrap();
    }
    put_psi(&e.proc, 5.0, 5.0, 5.0);
    put_vmstat(&e.proc, 100, 100);
    e
}

fn cfg(e: &Env) -> MonitorConfig {
    MonitorConfig {
        proc_root: e.proc.clone(),
        build_root: e.build.clone(),
        state_dir: e.state.clone(),
        note_dir: e.notes.clone(),
        self_pid: 4_000_009,
        max_pid_targets: 3,
        max_stop_secs: 600,
        cooldown_secs: 300,
    }
}

const HOT_PID: u32 = 4_000_100;
const PROTECTED_PID: u32 = 4_000_101;
const SELF_PID: u32 = 4_000_009;
const SMALL_PID: u32 = 4_000_103;

/// disk 逼迫の 1 tick 分の proc 状態を書いてから tick する（IO 差分が出るよう io_bytes は tick ごとに増やす）。
fn hot_tick(m: &mut Monitor, e: &Env, act: &mut dyn Actuator, now: u64, n: u64) -> TickReport {
    put_psi(&e.proc, 5.0, 5.0, 70.0);
    put_pid(&e.proc, HOT_PID, "cargo", 777, n * 1_000_000);
    put_pid(&e.proc, PROTECTED_PID, "claude", 888, n * 9_000_000);
    put_pid(&e.proc, SELF_PID, "parallelguard", 999, n * 9_000_000);
    put_pid(&e.proc, SMALL_PID, "rg", 555, n * 10);
    m.tick(now, act)
}

fn run3_hot(m: &mut Monitor, e: &Env, act: &mut dyn Actuator, t0: u64) -> Vec<TickReport> {
    (1..=3).map(|i| hot_tick(m, e, act, t0 + i, i)).collect()
}

// ------------------------------------------------------- 1. SysActuator

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn sys_actuator_default_kill_bin() {
    assert_eq!(SysActuator::default().kill_bin, PathBuf::from("/bin/kill"));
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn sys_actuator_stops_and_resumes_real_pid() {
    let child = spawn_sleep();
    let pid = child.0.id();
    let mut act = SysActuator::default();
    let t = Stopped::Pid { pid, starttime: 1 };
    act.stop(&t).unwrap();
    assert!(wait_state(pid, true, 3), "stop 後に state=T になること");
    act.resume(&t).unwrap();
    assert!(wait_state(pid, false, 3), "resume 後に T でなくなること");
    assert_eq!(proc_state(pid), Some('S'));
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn sys_actuator_nonzero_kill_is_err_for_stop_and_resume() {
    let child = spawn_sleep();
    let pid = child.0.id();
    let mut act = SysActuator {
        kill_bin: PathBuf::from("/bin/false"),
    };
    let t = Stopped::Pid { pid, starttime: 1 };
    assert!(act.stop(&t).is_err());
    assert!(act.resume(&t).is_err());
    assert_ne!(proc_state(pid), Some('T'), "Err なら実際には止まっていない");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn sys_actuator_missing_kill_bin_is_err() {
    let mut act = SysActuator {
        kill_bin: PathBuf::from("/nonexistent/kill-xyz"),
    };
    let t = Stopped::Pid {
        pid: 1,
        starttime: 1,
    };
    assert!(act.stop(&t).is_err());
    assert!(act.resume(&t).is_err());
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn sys_actuator_scope_writes_freeze_file() {
    let tmp = tempfile::tempdir().unwrap();
    let sc = put_scope(tmp.path(), "s1", false);
    let mut act = SysActuator::default();
    act.stop(&Stopped::Scope(sc.clone())).unwrap();
    assert_eq!(freeze_val(&sc), "1");
    act.resume(&Stopped::Scope(sc.clone())).unwrap();
    assert_eq!(freeze_val(&sc), "0");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn sys_actuator_scope_without_freeze_file_is_err() {
    let tmp = tempfile::tempdir().unwrap();
    let mut act = SysActuator::default();
    assert!(act.stop(&Stopped::Scope(tmp.path().join("nope"))).is_err());
    assert!(act
        .resume(&Stopped::Scope(tmp.path().join("nope")))
        .is_err());
}

// --------------------------------------------------------- 2. Monitor

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn start_corrupt_stopped_json_is_err() {
    let e = env();
    std::fs::write(e.state.join("stopped.json"), "{not json").unwrap();
    assert!(Monitor::start(cfg(&e)).is_err());
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn start_with_empty_state_is_ok() {
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    // 空始まり: 平常 tick では何も起きず resumed も無い。
    let r = m.tick(1, &mut FakeAct::default());
    assert!(r.resumed.is_empty() && r.stopped.is_empty() && r.errors.is_empty());
    assert_eq!(r.disk_event, DiskEvent::None);
    // PSI が読めた証拠: 平常でない memory で scope を凍結できる。
    let sc = put_scope(&e.build, "x.scope", false);
    put_psi(&e.proc, 5.0, 80.0, 5.0);
    assert_eq!(m.tick(2, &mut FakeAct::default()).memory_frozen, vec![sc]);
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn memory_flow_freezes_at_60_and_thaws_below_20() {
    let e = env();
    let sc = put_scope(&e.build, "a.scope", false);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    put_psi(&e.proc, 5.0, 65.0, 5.0);
    let r = m.tick(1, &mut act);
    assert_eq!(r.memory_frozen, vec![sc.clone()]);
    assert_eq!(freeze_val(&sc), "1");
    // 帯の中（20..60）では保持。
    put_psi(&e.proc, 5.0, 40.0, 5.0);
    let r = m.tick(2, &mut act);
    assert!(r.memory_thawed.is_empty() && r.memory_frozen.is_empty());
    assert_eq!(freeze_val(&sc), "1");
    put_psi(&e.proc, 5.0, 10.0, 5.0);
    let r = m.tick(3, &mut act);
    assert_eq!(r.memory_thawed, vec![sc.clone()]);
    assert_eq!(freeze_val(&sc), "0");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn memory_flow_ignores_children_without_cgroup_freeze() {
    let e = env();
    std::fs::create_dir_all(e.build.join("not-a-scope")).unwrap();
    let real = put_scope(&e.build, "real.scope", false);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    put_psi(&e.proc, 5.0, 90.0, 5.0);
    let r = m.tick(1, &mut FakeAct::default());
    assert_eq!(r.memory_frozen, vec![real], "scope だけが対象");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn memory_flow_does_not_thaw_scope_frozen_by_disk_flow() {
    let e = env();
    let sc = put_scope(&e.build, "d.scope", true);
    std::fs::write(
        e.state.join("stopped.json"),
        serde_json::to_vec(&vec![Stopped::Scope(sc.clone())]).unwrap(),
    )
    .unwrap();
    let other = put_scope(&e.build, "m.scope", true); // memory フローが凍結した scope（記録なし）
    let mut m = Monitor::start(cfg(&e)).unwrap();
    put_psi(&e.proc, 5.0, 5.0, 40.0); // memory は平常 → thaw 帯。io は帯の中で resume もしない
    let r = m.tick(1, &mut FakeAct::default());
    assert_eq!(
        r.memory_thawed,
        vec![other],
        "記録の無い凍結 scope だけ解凍する"
    );
    assert_eq!(
        freeze_val(&sc),
        "1",
        "disk フローが止めた scope を memory フローが解凍しない"
    );
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn disk_cause_stops_unfrozen_scopes_first_then_top_io_pids() {
    let e = env();
    let s1 = put_scope(&e.build, "u1.scope", false);
    let already = put_scope(&e.build, "f1.scope", true);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    assert_eq!(rs[0].disk_event, DiskEvent::None);
    assert_eq!(rs[1].disk_event, DiskEvent::None);
    let r = &rs[2];
    assert_eq!(r.disk_event, DiskEvent::Trigger);
    assert_eq!(r.cause, Some(Cause::Disk));
    assert_eq!(
        r.stopped.first(),
        Some(&Stopped::Scope(s1.clone())),
        "scope が先"
    );
    assert!(
        !r.stopped.contains(&Stopped::Scope(already)),
        "凍結済み scope は対象外"
    );
    assert!(r.stopped.contains(&Stopped::Pid {
        pid: HOT_PID,
        starttime: 777
    }));
    for banned in [PROTECTED_PID, SELF_PID] {
        assert!(
            !r.stopped
                .iter()
                .any(|s| matches!(s, Stopped::Pid { pid, .. } if *pid == banned)),
            "保護対象 {banned} を止めない"
        );
    }
    assert_eq!(act.stops, r.stopped);
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn disk_cause_respects_max_pid_targets() {
    let e = env();
    let mut c = cfg(&e);
    c.max_pid_targets = 1;
    let mut m = Monitor::start(c).unwrap();
    let mut act = FakeAct::default();
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    let pids: Vec<_> = rs[2]
        .stopped
        .iter()
        .filter_map(|s| match s {
            Stopped::Pid { pid, .. } => Some(*pid),
            Stopped::Scope(_) => None,
        })
        .collect();
    assert_eq!(pids, vec![HOT_PID], "IO 差分最大の 1 件だけ");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn disk_cause_skips_pid_with_unreadable_starttime() {
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    let mut rs = Vec::new();
    for i in 1..=3u64 {
        put_psi(&e.proc, 5.0, 5.0, 70.0);
        put_pid(&e.proc, HOT_PID, "cargo", 777, i * 1_000_000);
        // stat が壊れた pid（starttime が読めない）。IO 差分は最大。
        let d = e.proc.join("4000200");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("stat"), "garbage").unwrap();
        std::fs::write(d.join("comm"), "bad\n").unwrap();
        std::fs::write(
            d.join("io"),
            format!("read_bytes: {}\nwrite_bytes: 0\n", i * 50_000_000),
        )
        .unwrap();
        rs.push(m.tick(i, &mut act));
    }
    assert!(rs[2].stopped.contains(&Stopped::Pid {
        pid: HOT_PID,
        starttime: 777
    }));
    assert!(
        !rs[2]
            .stopped
            .iter()
            .any(|s| matches!(s, Stopped::Pid { pid: 4_000_200, .. })),
        "starttime が読めない pid は対象から外す"
    );
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn disk_flow_writes_note_with_psi_vmstat_and_targets() {
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    let note = rs[2].note.clone().expect("ノートのパスを報告する");
    assert!(note.starts_with(&e.notes));
    let text = std::fs::read_to_string(&note).unwrap();
    assert!(text.contains("70"), "io PSI: {text}");
    assert!(
        text.contains("pswpin") && text.contains("pswpout"),
        "vmstat: {text}"
    );
    assert!(text.contains(&HOT_PID.to_string()), "対象一覧: {text}");
    assert!(
        text.contains("cpu") && text.contains("memory") && text.contains("io"),
        "PSI 3 値: {text}"
    );
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn disk_flow_note_failure_stops_nothing() {
    let e = env();
    let mut c = cfg(&e);
    // note_dir をファイルにして作成不能にする。
    let bad = e.notes.join("file");
    std::fs::write(&bad, "x").unwrap();
    c.note_dir = bad;
    put_scope(&e.build, "u1.scope", false);
    let mut m = Monitor::start(c).unwrap();
    let mut act = FakeAct::default();
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    assert!(act.stops.is_empty(), "ノートが書けなければ何も止めない");
    assert!(rs[2].stopped.is_empty() && rs[2].note.is_none());
    assert!(!rs[2].errors.is_empty(), "失敗は errors に出す");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn disk_flow_saves_stopped_set_after_each_stop() {
    let e = env();
    let s1 = put_scope(&e.build, "u1.scope", false);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct {
        state_dir: Some(e.state.clone()),
        ..FakeAct::default()
    };
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    assert!(rs[2].stopped.len() >= 2, "scope + pid");
    // 2 件目の stop 直前の時点で、1 件目（scope）が stopped.json に記録済み。
    assert!(
        act.snapshots[1].contains(&s1.display().to_string()),
        "途中で落ちても記録が残る: {:?}",
        act.snapshots
    );
    let fin = std::fs::read_to_string(e.state.join("stopped.json")).unwrap();
    assert!(fin.contains(&HOT_PID.to_string()));
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn memory_cause_reports_cause_and_stops_nothing() {
    let e = env();
    put_scope(&e.build, "u1.scope", false);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    let mut last = None;
    for i in 1..=3u64 {
        put_vmstat(&e.proc, 100, 100 + i * 5000); // swap-out が増え続ける
        last = Some(hot_tick(&mut m, &e, &mut act, i, i));
    }
    let r = last.unwrap();
    assert_eq!(r.disk_event, DiskEvent::Trigger);
    assert_eq!(r.cause, Some(Cause::Memory));
    assert!(r.stopped.is_empty() && act.stops.is_empty());
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn missing_vmstat_is_undetermined_and_resolves_to_disk() {
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    std::fs::remove_file(e.proc.join("vmstat")).unwrap();
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    assert_eq!(rs[2].disk_event, DiskEvent::Trigger);
    assert_eq!(rs[2].cause, Some(Cause::Disk), "判定不能は Disk（制限側）");
    assert!(!act.stops.is_empty());
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn resume_after_three_calm_ticks_resumes_all_and_clears_state() {
    let e = env();
    let sc = put_scope(&e.build, "u1.scope", false);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    let rs = run3_hot(&mut m, &e, &mut act, 0);
    let stopped = rs[2].stopped.clone();
    assert!(!stopped.is_empty());
    let mut last = None;
    for i in 4..=6u64 {
        put_psi(&e.proc, 5.0, 5.0, 5.0);
        put_pid(&e.proc, HOT_PID, "cargo", 777, i * 1_000_000);
        last = Some(m.tick(i, &mut act));
    }
    let r = last.unwrap();
    assert_eq!(r.disk_event, DiskEvent::Resume);
    assert_eq!(r.resumed.len(), stopped.len());
    assert!(r.resumed.contains(&Stopped::Scope(sc)));
    let fin = std::fs::read_to_string(e.state.join("stopped.json")).unwrap();
    assert_eq!(serde_json::from_str::<Vec<Stopped>>(&fin).unwrap(), vec![]);
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn takeover_starts_in_stopped_state_and_resumes_inherited_set() {
    let e = env();
    let sc = put_scope(&e.build, "old.scope", true);
    std::fs::write(
        e.state.join("stopped.json"),
        serde_json::to_vec(&vec![Stopped::Scope(sc.clone())]).unwrap(),
    )
    .unwrap();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = FakeAct::default();
    // 引き継いだ停止は「停止中」: 熱い tick でも再 Trigger せず、平常 3 tick で resume。
    let r = hot_tick(&mut m, &e, &mut act, 1, 1);
    assert_eq!(r.disk_event, DiskEvent::None);
    assert!(act.stops.is_empty());
    let mut last = None;
    for i in 2..=4u64 {
        put_psi(&e.proc, 5.0, 5.0, 5.0);
        last = Some(m.tick(i, &mut act));
    }
    let r = last.unwrap();
    assert_eq!(r.disk_event, DiskEvent::Resume);
    assert_eq!(r.resumed, vec![Stopped::Scope(sc)]);
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn max_stop_secs_forces_resume_then_cooldown_blocks_retrigger() {
    let e = env();
    put_scope(&e.build, "u1.scope", false);
    let mut c = cfg(&e);
    c.max_stop_secs = 10;
    c.cooldown_secs = 1000;
    let mut m = Monitor::start(c).unwrap();
    let mut act = FakeAct::default();
    let rs = run3_hot(&mut m, &e, &mut act, 0); // t=3 で Trigger（停止開始 t=3）
    assert_eq!(rs[2].disk_event, DiskEvent::Trigger);
    let nstop = act.stops.len();
    assert!(nstop > 0);
    // IO は下がらないまま。上限前は resume しない。
    let r = hot_tick(&mut m, &e, &mut act, 8, 4);
    assert!(r.resumed.is_empty());
    // 停止開始から max_stop_secs 経過 → 強制 resume。
    let r = hot_tick(&mut m, &e, &mut act, 13, 5);
    assert_eq!(r.resumed.len(), nstop, "IO が下がっていなくても resume_all");
    let fin = std::fs::read_to_string(e.state.join("stopped.json")).unwrap();
    assert_eq!(serde_json::from_str::<Vec<Stopped>>(&fin).unwrap(), vec![]);
    // クールダウン中は熱いままでも再停止しない。
    for (k, t) in (14..=20u64).zip(14..=20u64) {
        let r = hot_tick(&mut m, &e, &mut act, t, k);
        assert_ne!(r.disk_event, DiskEvent::Trigger, "cooldown 中 t={t}");
    }
    assert_eq!(act.stops.len(), nstop, "cooldown 中は新規停止なし");
    // クールダウン明けは再び止められる。
    let mut retriggered = false;
    for i in 0..4u64 {
        let r = hot_tick(&mut m, &e, &mut act, 1100 + i, 30 + i);
        retriggered |= r.disk_event == DiskEvent::Trigger;
    }
    assert!(retriggered, "cooldown 明けは再 Trigger できる");
}

// ------------------------------------------------------------- 3. CLI

fn monitor_cmd(e: &Env) -> Command {
    let mut c = Command::new(BIN);
    c.arg("monitor")
        .env("PARALLELGUARD_STATE_DIR", &e.state)
        .env("PARALLELGUARD_PROC_ROOT", &e.proc)
        .env("PARALLELGUARD_BUILD_CGROUP", &e.build)
        .env("PARALLELGUARD_MONITOR_INTERVAL_MS", "100")
        .env("PARALLELGUARD_MONITOR_IDLE_EXIT_SECS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    c
}

/// timeout 内に終了すれば Some(status)。超過したら kill+wait して None（Drop でも保証）。
fn wait_exit(r: &mut Reap, secs: u64) -> Option<std::process::ExitStatus> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Some(s) = r.0.try_wait().unwrap() {
            return Some(s);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    None
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn cli_exits_0_after_idle_without_claude() {
    let e = env();
    put_pid(&e.proc, 4_000_300, "bash", 1, 0);
    let t0 = Instant::now();
    let mut c = Reap(monitor_cmd(&e).spawn().unwrap());
    let st = wait_exit(&mut c, 10).expect("数秒以内に終了する");
    assert_eq!(st.code(), Some(0));
    assert!(
        t0.elapsed() >= Duration::from_millis(800),
        "idle 計時（起動時刻起点で IDLE_EXIT_SECS=1）が経つまで終了しない: {:?}",
        t0.elapsed()
    );
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn cli_stays_alive_while_claude_present_then_exits_after_it_disappears() {
    let e = env();
    put_pid(&e.proc, 4_000_301, "claude", 1, 0);
    let mut c = Reap(monitor_cmd(&e).spawn().unwrap());
    assert!(
        wait_exit(&mut c, 3).is_none(),
        "claude がいる間は IDLE_EXIT を超えても生きる"
    );
    std::fs::remove_dir_all(e.proc.join("4000301")).unwrap();
    let st = wait_exit(&mut c, 10).expect("claude 消滅後 IDLE 秒で終了");
    assert_eq!(st.code(), Some(0));
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn cli_does_not_exit_while_stopped_set_nonempty() {
    let e = env();
    // 再開できない（cgroup.freeze の無い）scope が残っている → 空にならない。
    std::fs::write(
        e.state.join("stopped.json"),
        serde_json::to_vec(&vec![Stopped::Scope(e.build.join("ghost.scope"))]).unwrap(),
    )
    .unwrap();
    let mut c = Reap(monitor_cmd(&e).spawn().unwrap());
    assert!(
        wait_exit(&mut c, 3).is_none(),
        "StoppedSet が空でない間は idle でも終了しない"
    );
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn cli_second_instance_exits_0_with_already_running_message() {
    let e = env();
    let _leader = match try_become_leader(&e.state) {
        Determination::Known(Some(g)) => g,
        other => panic!("リーダー取得失敗: {other:?}"),
    };
    let mut c = Reap(monitor_cmd(&e).spawn().unwrap());
    let st = wait_exit(&mut c, 3).expect("即終了する");
    assert_eq!(st.code(), Some(0));
    let mut err = String::new();
    io::Read::read_to_string(c.0.stderr.as_mut().unwrap(), &mut err).unwrap();
    assert!(err.contains("既に"), "stderr: {err}");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn cli_undetermined_leader_election_exits_nonzero() {
    let e = env();
    // state_dir をファイルにして monitor.lock を開けなくする。
    let bad = e.state.join("afile");
    std::fs::write(&bad, "x").unwrap();
    let mut cmd = monitor_cmd(&e);
    cmd.env("PARALLELGUARD_STATE_DIR", &bad);
    let mut c = Reap(cmd.spawn().unwrap());
    let st = wait_exit(&mut c, 5).expect("即終了する");
    assert!(!st.success(), "判定不能は非0: {st:?}");
}

// ------------------------------------------------- 4. SessionStart 起動

fn session_start(e: &Env, extra: &[(&str, &str)], home: Option<&Path>) -> std::process::Output {
    use std::io::Write;
    let mut cmd = Command::new(BIN);
    cmd.arg("boundary")
        .env("PARALLELGUARD_PROC_ROOT", &e.proc)
        .env("PARALLELGUARD_BUILD_CGROUP", &e.build)
        .env("PARALLELGUARD_MONITOR_INTERVAL_MS", "100")
        .env("PARALLELGUARD_MONITOR_IDLE_EXIT_SECS", "1")
        .env("PARALLELGUARD_SHIM_DIR", e._tmp.path().join("shim"))
        .env_remove("PARALLELGUARD_MONITOR")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match home {
        Some(h) => {
            cmd.env("HOME", h).env_remove("PARALLELGUARD_STATE_DIR");
        }
        None => {
            cmd.env("PARALLELGUARD_STATE_DIR", &e.state);
        }
    }
    for (k, v) in extra {
        cmd.env(k, v);
    }
    let mut ch = Reap(cmd.spawn().unwrap());
    ch.0.stdin
        .take()
        .unwrap()
        .write_all(br#"{"hook_event_name":"SessionStart","session_id":"s-w3b"}"#)
        .unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if ch.0.try_wait().unwrap().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let status = ch.0.wait().unwrap();
    std::process::Output {
        status,
        stdout: Vec::new(),
        stderr: Vec::new(),
    }
}

fn events(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("events.jsonl")).unwrap_or_default()
}

/// ロックが保持されている瞬間があり、のちに解放されることを観測する。
fn observe_lock_cycle(state: &Path, hold_within: u64, release_within: u64) -> (bool, bool) {
    let end = Instant::now() + Duration::from_secs(hold_within);
    let mut held = false;
    while Instant::now() < end {
        if matches!(try_become_leader(state), Determination::Known(None)) {
            held = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let end = Instant::now() + Duration::from_secs(release_within);
    let mut released = false;
    while Instant::now() < end {
        if matches!(try_become_leader(state), Determination::Known(Some(_))) {
            released = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    (held, released)
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn session_start_with_monitor_on_launches_detached_monitor_that_then_exits() {
    let e = env();
    let out = session_start(&e, &[("PARALLELGUARD_MONITOR", "on")], None);
    assert_eq!(
        out.status.code(),
        Some(0),
        "boundary 自体は観測 hook: exit 0"
    );
    assert!(
        events(&e.state).contains("monitor"),
        "events: {}",
        events(&e.state)
    );
    let (held, released) = observe_lock_cycle(&e.state, 3, 8);
    assert!(held, "monitor が実際に起動してロックを保持した");
    assert!(released, "idle 後に monitor が終了しロックが再取得できる");
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn session_start_with_temp_state_dir_and_no_opt_in_does_not_launch() {
    let e = env();
    let out = session_start(&e, &[], None);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        !events(&e.state).contains("monitor"),
        "events: {}",
        events(&e.state)
    );
    assert!(
        matches!(try_become_leader(&e.state), Determination::Known(Some(_))),
        "monitor は起動していない"
    );
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn session_start_with_monitor_off_does_not_launch_even_for_default_state_dir() {
    let e = env();
    let home = e._tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let st = home.join(".parallelguard").join("state");
    let out = session_start(&e, &[("PARALLELGUARD_MONITOR", "off")], Some(&home));
    assert_eq!(out.status.code(), Some(0));
    assert!(!events(&st).contains("monitor"), "events: {}", events(&st));
}

#[test]
#[ignore = "RED(pg-w3b): 実装待ち"]
fn session_start_with_default_state_dir_launches_without_opt_in() {
    let e = env();
    let home = e._tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let st = home.join(".parallelguard").join("state");
    let out = session_start(&e, &[], Some(&home));
    assert_eq!(out.status.code(), Some(0));
    assert!(events(&st).contains("monitor"), "events: {}", events(&st));
    let (held, released) = observe_lock_cycle(&st, 3, 8);
    assert!(held && released);
}
