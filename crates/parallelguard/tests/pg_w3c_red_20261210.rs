//! pg-w3c: kill escalation を監視 tick に配線する RED テスト
//! （独立テスト作成者が書いた。実装者の自己検証ではない）。ユーザー裁定 2026-12-10。
//!
//! 閾値: PSI >= 90 が 120 秒継続（6 サンプル以上）。BuildScope 優先、次に Claude セッション。
//! 退避ノートが書けなければ kill しない。fake Actuator で記録し、実 SIGKILL は使わない
//! （SysActuator の -TERM/-KILL だけ実 `sleep 30` 子で確認し、Drop で必ず後始末する）。
//!
//! 全テストは `#[ignore]` で RED を保持する（実装者が GREEN にして ignore を外す）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::escalation::EscalationPolicy;
use parallelguard::monitor::*;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SELF_PID: u32 = 4242;

// ------------------------------------------------------------ ヘルパ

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

fn wait_exit(c: &mut Reap, secs: u64) -> bool {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if c.0.try_wait().unwrap().is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

/// cpu だけを動かす（memory/io は平常。既存の memory/disk フローを発火させない）。
fn put_cpu(root: &Path, cpu: f64) {
    let d = root.join("pressure");
    std::fs::create_dir_all(&d).unwrap();
    for (n, v) in [("cpu", cpu), ("memory", 5.0), ("io", 5.0)] {
        std::fs::write(
            d.join(n),
            format!("some avg10={v:.2} avg60=0.00 avg300=0.00 total=0\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n"),
        )
        .unwrap();
    }
}

fn put_proc(root: &Path, pid: u32, comm: &str, start: u64, rss_kb: Option<u64>) {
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
        "rchar: 0\nwchar: 0\nsyscr: 0\nsyscw: 0\nread_bytes: 0\nwrite_bytes: 0\ncancelled_write_bytes: 0\n",
    )
    .unwrap();
    if let Some(k) = rss_kb {
        std::fs::write(d.join("status"), format!("Name:\t{comm}\nVmRSS:\t{k} kB\n")).unwrap();
    }
}

fn put_session(sessions: &Path, pid: u32, sid: &str, cwd: &str, proc_start: &str) {
    std::fs::create_dir_all(sessions).unwrap();
    std::fs::write(
        sessions.join(format!("{pid}.json")),
        format!(
            r#"{{"pid":{pid},"sessionId":"{sid}","cwd":"{cwd}","procStart":"{proc_start}","kind":"interactive"}}"#
        ),
    )
    .unwrap();
}

fn put_build_scope(build: &Path, name: &str, procs: &str) -> PathBuf {
    let d = build.join(name);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("cgroup.freeze"), "0\n").unwrap();
    std::fs::write(d.join("cgroup.procs"), procs).unwrap();
    std::fs::write(d.join("cgroup.kill"), "0\n").unwrap();
    d
}

fn kill_file(scope: &Path) -> String {
    std::fs::read_to_string(scope.join("cgroup.kill"))
        .unwrap()
        .trim()
        .to_owned()
}

#[derive(Default)]
struct Fake {
    kills: Vec<(KillTarget, KillSignal)>,
}
impl Actuator for Fake {
    fn stop(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(())
    }
    fn resume(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(())
    }
    fn kill(&mut self, t: &KillTarget, sig: KillSignal) -> io::Result<()> {
        self.kills.push((t.clone(), sig));
        Ok(())
    }
}

struct Env {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    proc: PathBuf,
    build: PathBuf,
    state: PathBuf,
    notes: PathBuf,
    sessions: PathBuf,
}

fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().to_path_buf();
    let e = Env {
        root: p.clone(),
        proc: p.join("proc"),
        build: p.join("build"),
        state: p.join("state"),
        notes: p.join("notes"),
        sessions: p.join("sessions"),
        _tmp: tmp,
    };
    for d in [&e.proc, &e.build, &e.state, &e.notes, &e.sessions] {
        std::fs::create_dir_all(d).unwrap();
    }
    put_cpu(&e.proc, 5.0);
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
        sessions_dir: e.sessions.clone(),
        escalation: EscalationPolicy {
            high_at: 90.0,
            sustained_secs: 120,
            min_samples: 6,
        },
        term_grace_secs: 10,
    }
}

fn tick_at(m: &mut Monitor, e: &Env, act: &mut Fake, now: u64, cpu: f64) -> TickReport {
    put_cpu(&e.proc, cpu);
    m.tick(now, act)
}

/// 24 秒刻みで `n` 点、すべて `cpu`。最後の tick の報告も返す。
fn run_steady(m: &mut Monitor, e: &Env, act: &mut Fake, n: u64, cpu: f64) -> Vec<TickReport> {
    (0..n).map(|i| tick_at(m, e, act, i * 24, cpu)).collect()
}

fn rescue_notes(e: &Env) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(&e.notes)
        .map(|d| {
            d.filter_map(Result::ok)
                .map(|x| x.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("rescue-"))
                })
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

fn is_term_or_kill_sent(r: &TickReport) -> bool {
    matches!(
        r.escalation,
        Some(
            EscalationReport::Killed { .. }
                | EscalationReport::TermSent { .. }
                | EscalationReport::KillSent { .. }
        )
    )
}

/// 標準の Claude 1 体（pid 300, starttime 7000, セッション json 付き）。
fn put_claude(e: &Env, pid: u32, start: u64, rss: u64, sid: &str, cwd: &str) {
    put_proc(&e.proc, pid, "claude", start, Some(rss));
    put_session(&e.sessions, pid, sid, cwd, &start.to_string());
}

// ------------------------------------------------------------ 閾値

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_kill_when_window_shorter_than_sustained() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    // 6 点だが幅 60 秒（< 100 秒）。
    for i in 0..6u64 {
        let r = tick_at(&mut m, &e, &mut act, i * 12, 95.0);
        assert!(!is_term_or_kill_sent(&r), "継続不足で発火: {r:?}");
    }
    assert_eq!(kill_file(&scope), "0");
    assert!(act.kills.is_empty());
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_kill_when_too_few_samples() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    // 幅 120 秒だが 5 点（< 6）。
    for (i, t) in [0u64, 30, 60, 90, 120].iter().enumerate() {
        let r = tick_at(&mut m, &e, &mut act, *t, 95.0);
        assert!(!is_term_or_kill_sent(&r), "点 {i} で発火: {r:?}");
    }
    assert_eq!(kill_file(&scope), "0");
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn kills_build_scope_when_sustained() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    for r in &reps[..5] {
        assert!(!is_term_or_kill_sent(r), "早すぎる発火: {r:?}");
    }
    assert_eq!(kill_file(&scope), "1", "cgroup.kill に 1 が書かれる");
    match &reps[5].escalation {
        Some(EscalationReport::Killed { label }) => {
            assert!(label.contains("s1"), "label は scope のパス: {label}");
        }
        other => panic!("Killed 以外: {other:?}"),
    }
    assert!(
        act.kills.is_empty(),
        "scope は cgroup.kill で殺す（シグナルではない）"
    );
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_kill_while_low_sample_in_window_then_fires_after() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    // t=24 だけ 50。窓 [last-120, last] にある間は発火しない（t=0..=144）。
    for t in (0..=144u64).step_by(24) {
        let cpu = if t == 24 { 50.0 } else { 95.0 };
        let r = tick_at(&mut m, &e, &mut act, t, cpu);
        assert!(!is_term_or_kill_sent(&r), "t={t} で発火: {r:?}");
    }
    assert_eq!(kill_file(&scope), "0");
    // t=168: 窓 [48,168] に 50 が無く 6 点 → 発火。
    let r = tick_at(&mut m, &e, &mut act, 168, 95.0);
    assert!(
        matches!(r.escalation, Some(EscalationReport::Killed { .. })),
        "{r:?}"
    );
    assert_eq!(kill_file(&scope), "1");
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_kill_when_psi_unmeasured_in_window() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    // memory の PSI ファイルを消して「測れない」にする。
    put_cpu(&e.proc, 95.0);
    std::fs::remove_file(e.proc.join("pressure").join("memory")).unwrap();
    for t in (0..=240u64).step_by(24) {
        std::fs::write(
            e.proc.join("pressure").join("cpu"),
            "some avg10=95.00 avg60=0.00 avg300=0.00 total=0\n",
        )
        .unwrap();
        let r = m.tick(t, &mut act);
        assert!(!is_term_or_kill_sent(&r), "t={t} 測れない窓で発火: {r:?}");
    }
    assert_eq!(kill_file(&scope), "0");
    assert!(act.kills.is_empty());
}

// ------------------------------------------------------------ 対象選択

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn build_scope_chosen_before_claude() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    put_claude(&e, 300, 7000, 9000, "sid-300", "/work/a");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(kill_file(&scope), "1");
    assert!(act.kills.is_empty(), "Claude には触れない: {:?}", act.kills);
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn empty_scope_not_candidate_claude_chosen() {
    let e = env();
    let scope = put_build_scope(&e.build, "empty", "");
    put_claude(&e, 300, 7000, 9000, "sid-300", "/work/a");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(kill_file(&scope), "0");
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 })
    );
    assert_eq!(
        act.kills,
        vec![(
            KillTarget::Pid {
                pid: 300,
                starttime: 7000
            },
            KillSignal::Term
        )]
    );
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn largest_vmrss_claude_chosen_tie_by_pid() {
    let e = env();
    put_claude(&e, 300, 7000, 1000, "sid-300", "/w/300");
    put_claude(&e, 302, 7002, 5000, "sid-302", "/w/302");
    put_claude(&e, 301, 7001, 5000, "sid-301", "/w/301");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 301 })
    );
    assert_eq!(
        act.kills,
        vec![(
            KillTarget::Pid {
                pid: 301,
                starttime: 7001
            },
            KillSignal::Term
        )]
    );
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn claude_without_valid_session_json_excluded() {
    let e = env();
    // RSS 最大だが json 無し / 壊れ。
    put_proc(&e.proc, 400, "claude", 8000, Some(99999));
    put_proc(&e.proc, 401, "claude", 8001, Some(88888));
    std::fs::write(e.sessions.join("401.json"), "{ これは json ではない").unwrap();
    put_claude(&e, 300, 7000, 10, "sid-300", "/w/300");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 })
    );
    assert_eq!(act.kills.len(), 1);
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_target_when_only_jsonless_claude() {
    let e = env();
    put_proc(&e.proc, 400, "claude", 8000, Some(99999));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(reps[5].escalation, Some(EscalationReport::NoTarget));
    assert!(act.kills.is_empty());
    assert!(
        rescue_notes(&e).is_empty(),
        "誰か分からないので退避ノートも書かない"
    );
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn proc_start_mismatch_claude_excluded() {
    let e = env();
    // stat の starttime は 8000、json の procStart は 1（別プロセスのもの）。
    put_proc(&e.proc, 400, "claude", 8000, Some(99999));
    put_session(&e.sessions, 400, "sid-old", "/w/old", "1");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(reps[5].escalation, Some(EscalationReport::NoTarget));
    assert!(act.kills.is_empty());
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn comm_matches_case_insensitive_prefix() {
    let e = env();
    put_proc(&e.proc, 300, "Claude-code", 7000, Some(10));
    put_session(&e.sessions, 300, "sid-300", "/w/300", "7000");
    put_proc(&e.proc, 301, "notclaude", 7001, Some(99999));
    put_session(&e.sessions, 301, "sid-301", "/w/301", "7001");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 })
    );
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn self_and_pid1_not_candidates() {
    let e = env();
    put_claude(&e, SELF_PID, 6000, 99999, "sid-self", "/w/self");
    put_claude(&e, 1, 1, 88888, "sid-init", "/");
    // monitor 自身の pid だけを含む scope も候補にしない。
    let scope = put_build_scope(&e.build, "selfscope", &format!("{SELF_PID}\n"));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::NoTarget),
        "{:?}",
        reps[5]
    );
    assert!(act.kills.is_empty(), "{:?}", act.kills);
    assert_eq!(kill_file(&scope), "0");
}

// ------------------------------------------------------------ 退避ノート

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn rescue_note_has_session_cwd_history() {
    let e = env();
    put_claude(&e, 300, 7000, 100, "sid-abc-300", "/work/proj-x");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    run_steady(&mut m, &e, &mut act, 6, 95.0);
    let notes = rescue_notes(&e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let body = std::fs::read_to_string(&notes[0]).unwrap();
    assert!(body.contains("sid-abc-300"), "{body}");
    assert!(body.contains("/work/proj-x"), "{body}");
    assert!(body.contains("95.00"), "圧力値: {body}");
    assert!(body.contains("- 120:"), "最後のサンプル時刻 120: {body}");
    assert!(body.contains("- 0:"), "最初のサンプル時刻 0: {body}");
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn build_scope_note_uses_dash_session_and_cwd() {
    let e = env();
    put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    run_steady(&mut m, &e, &mut act, 6, 95.0);
    let notes = rescue_notes(&e);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let body = std::fs::read_to_string(&notes[0]).unwrap();
    assert!(body.contains("- session_id: -"), "{body}");
    assert!(body.contains("- cwd: -"), "{body}");
    assert!(body.contains("s1"), "target に scope パス: {body}");
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn note_unwritable_means_no_kill() {
    for with_scope in [true, false] {
        let e = env();
        let scope = put_build_scope(&e.build, "s1", "500\n");
        if !with_scope {
            std::fs::remove_dir_all(&scope).unwrap();
            put_claude(&e, 300, 7000, 100, "sid-300", "/w/300");
        }
        // note_dir の親が通常ファイル → create_dir_all が失敗する（root でも書けない）。
        let blocker = e.root.join("blocker");
        std::fs::write(&blocker, "x").unwrap();
        let mut c = cfg(&e);
        c.note_dir = blocker.join("notes");
        let mut m = Monitor::start(c).unwrap();
        let mut act = Fake::default();
        let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
        assert_eq!(
            reps[5].escalation,
            Some(EscalationReport::NoteFailedNotKilled),
            "with_scope={with_scope}: {:?}",
            reps[5]
        );
        assert!(act.kills.is_empty(), "シグナルが送られた: {:?}", act.kills);
        if with_scope {
            assert_eq!(kill_file(&scope), "0", "cgroup.kill が書かれた");
        }
    }
}

// ------------------------------------------------------------ SIGTERM → SIGKILL

fn term_sent_env() -> (Env, Monitor, Fake) {
    let e = env();
    put_claude(&e, 300, 7000, 100, "sid-300", "/w/300");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    let reps = run_steady(&mut m, &e, &mut act, 6, 95.0);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 })
    );
    (e, m, act)
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn sigkill_after_grace_if_still_alive() {
    let (e, mut m, mut act) = term_sent_env();
    // 猶予内（T=120, grace=10）では KILL しない。
    let r = tick_at(&mut m, &e, &mut act, 125, 95.0);
    assert_ne!(
        r.escalation,
        Some(EscalationReport::KillSent { pid: 300 }),
        "{r:?}"
    );
    assert_eq!(act.kills.len(), 1, "{:?}", act.kills);
    // 猶予経過後も同じ pid・同じ starttime で生存 → KILL。
    let r = tick_at(&mut m, &e, &mut act, 131, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::KillSent { pid: 300 }),
        "{r:?}"
    );
    assert_eq!(
        act.kills.last().unwrap(),
        &(
            KillTarget::Pid {
                pid: 300,
                starttime: 7000
            },
            KillSignal::Kill
        )
    );
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_sigkill_if_gone_after_term() {
    let (e, mut m, mut act) = term_sent_env();
    std::fs::remove_dir_all(e.proc.join("300")).unwrap();
    for t in [131u64, 140, 160] {
        let r = tick_at(&mut m, &e, &mut act, t, 95.0);
        assert!(
            !matches!(r.escalation, Some(EscalationReport::KillSent { .. })),
            "{r:?}"
        );
    }
    assert_eq!(act.kills.len(), 1, "TERM だけ: {:?}", act.kills);
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn no_sigkill_if_starttime_changed() {
    let (e, mut m, mut act) = term_sent_env();
    // 同じ pid を別プロセスが再利用した状況。
    put_proc(&e.proc, 300, "claude", 9999, Some(100));
    for t in [131u64, 140, 160] {
        let r = tick_at(&mut m, &e, &mut act, t, 95.0);
        assert!(
            !matches!(r.escalation, Some(EscalationReport::KillSent { .. })),
            "{r:?}"
        );
    }
    assert_eq!(act.kills.len(), 1, "TERM だけ: {:?}", act.kills);
}

// ------------------------------------------------------------ 連続 kill 防止

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn history_cleared_after_kill_no_rekill_until_sustained_again() {
    let e = env();
    let scope = put_build_scope(&e.build, "s1", "500\n");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Fake::default();
    run_steady(&mut m, &e, &mut act, 6, 95.0); // t=0..=120 で kill
    assert_eq!(kill_file(&scope), "1");
    std::fs::write(scope.join("cgroup.kill"), "0\n").unwrap();
    // t=144..=240（5 点）: 履歴が空から貯まり直すので発火しない。
    for t in [144u64, 168, 192, 216, 240] {
        let r = tick_at(&mut m, &e, &mut act, t, 95.0);
        assert!(!is_term_or_kill_sent(&r), "t={t} で連続 kill: {r:?}");
    }
    assert_eq!(kill_file(&scope), "0", "履歴クリア前の点で再 kill した");
    // t=264: 144..=264 の 6 点で再び条件成立。
    let r = tick_at(&mut m, &e, &mut act, 264, 95.0);
    assert!(
        matches!(r.escalation, Some(EscalationReport::Killed { .. })),
        "{r:?}"
    );
    assert_eq!(kill_file(&scope), "1");
}

// ------------------------------------------------------------ SysActuator

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn sys_actuator_term_ends_real_process() {
    let mut child = spawn_sleep();
    let pid = child.0.id();
    let mut act = SysActuator::default();
    act.kill(&KillTarget::Pid { pid, starttime: 0 }, KillSignal::Term)
        .unwrap();
    assert!(wait_exit(&mut child, 5), "TERM で終了しない");
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn sys_actuator_kill_ends_real_process() {
    let mut child = spawn_sleep();
    let pid = child.0.id();
    let mut act = SysActuator::default();
    act.kill(&KillTarget::Pid { pid, starttime: 0 }, KillSignal::Kill)
        .unwrap();
    assert!(wait_exit(&mut child, 5), "KILL で終了しない");
}

#[test]
#[ignore = "RED(pg-w3c): 実装待ち"]
fn sys_actuator_failing_kill_bin_is_err() {
    let mut child = spawn_sleep();
    let pid = child.0.id();
    let mut act = SysActuator {
        kill_bin: PathBuf::from("/bin/false"),
    };
    assert!(act
        .kill(&KillTarget::Pid { pid, starttime: 0 }, KillSignal::Term)
        .is_err());
    assert!(act
        .kill(&KillTarget::Pid { pid, starttime: 0 }, KillSignal::Kill)
        .is_err());
    assert!(child.0.try_wait().unwrap().is_none(), "生存しているはず");
}
