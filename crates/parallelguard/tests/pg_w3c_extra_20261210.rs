//! pg-w3c 追加テスト（独立テスト作成者。実装者の自己検証ではない）。
//!
//! kill escalation で最も危険な「誤って kill する／kill の失敗を成功扱いする」側を重点的に
//! 突く。fake /proc・cgroup・sessions と fake Actuator のみ（実 kill は SysActuator の
//! cgroup.kill 書き込み確認だけで、tempdir 上のファイルに書く）。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::escalation::EscalationPolicy;
use parallelguard::monitor::*;
use std::io;
use std::path::{Path, PathBuf};

const SELF_PID: u32 = 4242;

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

fn put_proc_state(root: &Path, pid: u32, comm: &str, start: u64, rss_kb: Option<u64>, st: char) {
    let d = root.join(pid.to_string());
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(
        d.join("stat"),
        format!("{pid} ({comm}) {st} 1 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 {start} 0 0 18446744073709551615\n"),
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

fn put_proc(root: &Path, pid: u32, comm: &str, start: u64, rss_kb: Option<u64>) {
    put_proc_state(root, pid, comm, start, rss_kb, 'S');
}

/// `procStart` を生の JSON 断片で渡す（文字列・数値の両方を試すため）。`pid_field` も任意。
fn put_session_raw(
    sessions: &Path,
    file_pid: u32,
    json_pid: u32,
    sid: &str,
    proc_start_json: &str,
) {
    std::fs::create_dir_all(sessions).unwrap();
    std::fs::write(
        sessions.join(format!("{file_pid}.json")),
        format!(
            r#"{{"pid":{json_pid},"sessionId":"{sid}","cwd":"/w/{file_pid}","procStart":{proc_start_json},"kind":"interactive"}}"#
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
struct Flaky {
    kills: Vec<(KillTarget, KillSignal)>,
    resumes: Vec<Stopped>,
    fail_term: bool,
    fail_kill_n: usize,
}
impl Actuator for Flaky {
    fn stop(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(())
    }
    fn resume(&mut self, t: &Stopped) -> io::Result<()> {
        self.resumes.push(t.clone());
        Ok(())
    }
    fn kill(&mut self, t: &KillTarget, sig: KillSignal) -> io::Result<()> {
        self.kills.push((t.clone(), sig));
        match sig {
            KillSignal::Term if self.fail_term => Err(io::Error::other("fake term failure")),
            KillSignal::Kill if self.fail_kill_n > 0 => {
                self.fail_kill_n -= 1;
                Err(io::Error::other("fake kill failure"))
            }
            _ => Ok(()),
        }
    }
}

struct Env {
    _tmp: tempfile::TempDir,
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

fn cfg_grace(e: &Env, grace: u64) -> MonitorConfig {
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
        term_grace_secs: grace,
    }
}

fn cfg(e: &Env) -> MonitorConfig {
    cfg_grace(e, 10)
}

fn tick_at(m: &mut Monitor, e: &Env, act: &mut Flaky, now: u64, cpu: f64) -> TickReport {
    put_cpu(&e.proc, cpu);
    m.tick(now, act)
}

/// 24 秒刻みで 6 点（t=0..120）。6 点目で発火する。
fn run6(m: &mut Monitor, e: &Env, act: &mut Flaky) -> Vec<TickReport> {
    (0..6u64)
        .map(|i| tick_at(m, e, act, i * 24, 95.0))
        .collect()
}

fn put_claude(e: &Env, pid: u32, start: u64, rss: Option<u64>) {
    put_proc(&e.proc, pid, "claude", start, rss);
    put_session_raw(
        &e.sessions,
        pid,
        pid,
        &format!("sid-{pid}"),
        &format!("\"{start}\""),
    );
}

fn term(pid: u32, starttime: u64) -> (KillTarget, KillSignal) {
    (KillTarget::Pid { pid, starttime }, KillSignal::Term)
}
fn kill9(pid: u32, starttime: u64) -> (KillTarget, KillSignal) {
    (KillTarget::Pid { pid, starttime }, KillSignal::Kill)
}

/// claude 300 に TERM を送った直後の状態（grace=10, TERM は t=120）。
fn term_sent_env() -> (Env, Monitor, Flaky) {
    let e = env();
    put_claude(&e, 300, 7000, Some(100));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{:?}",
        reps[5]
    );
    (e, m, act)
}

// ------------------------------------------------------------ 1. SIGKILL 失敗の再試行

#[test]
fn x01_sigkill_failure_is_retried_next_tick_not_dropped() {
    let (e, mut m, mut act) = term_sent_env();
    act.fail_kill_n = 1;
    let r = tick_at(&mut m, &e, &mut act, 131, 95.0);
    assert!(!r.errors.is_empty(), "KILL 失敗は errors に残す: {r:?}");
    assert!(
        !matches!(r.escalation, Some(EscalationReport::KillSent { .. })),
        "失敗を KillSent と報告しない: {r:?}"
    );
    // 次 tick で同じ pending を再試行し、成功したら KillSent。
    let r = tick_at(&mut m, &e, &mut act, 140, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::KillSent { pid: 300 }),
        "{r:?}"
    );
    assert_eq!(
        act.kills,
        vec![term(300, 7000), kill9(300, 7000), kill9(300, 7000)]
    );
    // 成功後は pending が消え、同じ pid への KILL を繰り返さない。
    tick_at(&mut m, &e, &mut act, 150, 95.0);
    assert_eq!(act.kills.len(), 3, "{:?}", act.kills);
}

// ------------------------------------------------------------ 2. 生死判定不能なら KILL しない

#[test]
fn x02_unreadable_stat_after_term_means_no_sigkill_and_error() {
    let (e, mut m, mut act) = term_sent_env();
    let stat = e.proc.join("300").join("stat");
    std::fs::remove_file(&stat).unwrap();
    std::fs::create_dir(&stat).unwrap(); // 読めない（EISDIR）= 存在はするが判定不能
    for t in [131u64, 140] {
        let r = tick_at(&mut m, &e, &mut act, t, 95.0);
        assert!(
            !r.errors.is_empty(),
            "t={t}: 判定不能は errors に残す: {r:?}"
        );
        assert!(
            !matches!(r.escalation, Some(EscalationReport::KillSent { .. })),
            "t={t}: {r:?}"
        );
    }
    assert_eq!(act.kills, vec![term(300, 7000)], "判定不能で KILL しない");
    // 読めるようになり同一性が確認できれば、pending は残っていて KILL される。
    std::fs::remove_dir(&stat).unwrap();
    put_proc(&e.proc, 300, "claude", 7000, Some(100));
    let r = tick_at(&mut m, &e, &mut act, 150, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::KillSent { pid: 300 }),
        "{r:?}"
    );
}

#[test]
fn x02b_unparseable_stat_after_term_means_no_sigkill() {
    let (e, mut m, mut act) = term_sent_env();
    std::fs::write(e.proc.join("300").join("stat"), "garbage without paren\n").unwrap();
    let r = tick_at(&mut m, &e, &mut act, 131, 95.0);
    assert!(!r.errors.is_empty(), "{r:?}");
    assert_eq!(act.kills, vec![term(300, 7000)]);
}

// ------------------------------------------------------------ 3. SIGTERM 失敗は成功扱いしない

#[test]
fn x03_sigterm_failure_is_error_and_history_kept_for_retry() {
    let e = env();
    put_claude(&e, 300, 7000, Some(100));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky {
        fail_term: true,
        ..Flaky::default()
    };
    let reps = run6(&mut m, &e, &mut act);
    assert!(!reps[5].errors.is_empty(), "{:?}", reps[5]);
    assert!(
        !matches!(
            reps[5].escalation,
            Some(EscalationReport::TermSent { .. } | EscalationReport::Killed { .. })
        ),
        "失敗を成功と報告しない: {:?}",
        reps[5]
    );
    // 履歴はクリアされていない → 次 tick で再び TERM を試みる（pending は無い）。
    let r = tick_at(&mut m, &e, &mut act, 144, 95.0);
    assert!(!r.errors.is_empty(), "{r:?}");
    assert_eq!(act.kills, vec![term(300, 7000), term(300, 7000)]);
    // 回復したら TermSent。
    act.fail_term = false;
    let r = tick_at(&mut m, &e, &mut act, 168, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{r:?}"
    );
    // KILL は TERM 成功の後だけ。TERM 失敗中に KILL を送っていない。
    assert!(act.kills.iter().all(|(_, s)| *s == KillSignal::Term));
}

// ------------------------------------------------------------ 4. 時計が戻ったら履歴クリア

#[test]
fn x04_clock_going_backwards_clears_history_and_does_not_kill() {
    let e = env();
    put_claude(&e, 300, 7000, Some(100));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    // 高い時刻で 5 点（まだ発火しない）。
    for i in 0..5u64 {
        let r = tick_at(&mut m, &e, &mut act, 1000 + i * 24, 95.0);
        assert!(r.escalation.is_none(), "{r:?}");
    }
    // 時計が戻る。履歴は捨てられ、ここから 120 秒・6 点を満たすまで kill しない。
    for i in 0..5u64 {
        let r = tick_at(&mut m, &e, &mut act, i * 24, 95.0);
        assert!(r.escalation.is_none(), "戻った後 i={i}: {r:?}");
    }
    assert!(act.kills.is_empty(), "{:?}", act.kills);
    let r = tick_at(&mut m, &e, &mut act, 120, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "戻った時点を起点に 120 秒で発火: {r:?}"
    );
}

#[test]
fn x04b_small_backwards_jump_cannot_complete_a_stale_window() {
    // 古い履歴を残したまま時計が少し戻ると、span(1000..1110)=110 と 6 点が揃ってしまう。
    // 戻った時点で履歴を捨てているので、この tick では kill しない。
    let e = env();
    put_claude(&e, 300, 7000, Some(100));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    for t in [1000u64, 1030, 1060, 1090, 1120] {
        let r = tick_at(&mut m, &e, &mut act, t, 95.0);
        assert!(r.escalation.is_none(), "t={t}: {r:?}");
    }
    let r = tick_at(&mut m, &e, &mut act, 1110, 95.0);
    assert!(r.escalation.is_none(), "{r:?}");
    assert!(act.kills.is_empty(), "{:?}", act.kills);
}

// ------------------------------------------------------------ 5. cgroup.kill が書けない

#[test]
fn x05_unwritable_cgroup_kill_is_error_never_killed_and_never_created() {
    for variant in ["missing", "directory"] {
        let e = env();
        let scope = put_build_scope(&e.build, "s1.scope", "500\n");
        put_claude(&e, 300, 7000, Some(100)); // フォールバックで Claude を殺さないこと
        let kf = scope.join("cgroup.kill");
        std::fs::remove_file(&kf).unwrap();
        if variant == "directory" {
            std::fs::create_dir(&kf).unwrap();
        }
        let mut m = Monitor::start(cfg(&e)).unwrap();
        let mut act = Flaky::default();
        let reps = run6(&mut m, &e, &mut act);
        assert!(!reps[5].errors.is_empty(), "{variant}: {:?}", reps[5]);
        assert!(
            !matches!(reps[5].escalation, Some(EscalationReport::Killed { .. })),
            "{variant}: 失敗を Killed と報告しない: {:?}",
            reps[5]
        );
        assert!(act.kills.is_empty(), "{variant}: {:?}", act.kills);
        if variant == "missing" {
            assert!(!kf.exists(), "cgroup.kill を作ってはいけない");
        } else {
            assert!(kf.is_dir());
        }
        // 履歴は残り、次 tick でも再試行して errors に残る。
        let r = tick_at(&mut m, &e, &mut act, 144, 95.0);
        assert!(!r.errors.is_empty(), "{variant}: {r:?}");
        assert!(!matches!(
            r.escalation,
            Some(EscalationReport::Killed { .. })
        ));
    }
}

// ------------------------------------------------------------ 6. VmRSS 不明・procStart 数値

#[test]
fn x06_unreadable_vmrss_claude_is_last_but_still_a_candidate() {
    let e = env();
    put_claude(&e, 300, 7000, None); // pid は小さいが VmRSS 不明
    put_claude(&e, 301, 7001, Some(10));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 301 }),
        "{:?}",
        reps[5]
    );
    // 唯一の候補なら VmRSS 不明でも対象になる（0 に潰して除外もしない）。
    let e = env();
    put_claude(&e, 300, 7000, None);
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{:?}",
        reps[5]
    );
}

#[test]
fn x06b_numeric_proc_start_matching_is_candidate_mismatch_is_excluded() {
    // 実挙動の固定: JSON 数値の procStart でも starttime と一致すれば候補になる。
    let e = env();
    put_proc(&e.proc, 300, "claude", 7000, Some(100));
    put_session_raw(&e.sessions, 300, 300, "sid-300", "7000");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{:?}",
        reps[5]
    );
    // 数値でも不一致なら殺さない（pid 再利用の別プロセス）。
    let e = env();
    put_proc(&e.proc, 300, "claude", 7000, Some(100));
    put_session_raw(&e.sessions, 300, 300, "sid-300", "6999");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(reps[5].escalation, Some(EscalationReport::NoTarget));
    assert!(act.kills.is_empty());
}

// ------------------------------------------------------------ 7. 複数 BuildScope は 1 つだけ

#[test]
fn x07_multiple_build_scopes_kill_exactly_one_path_ascending_first() {
    let e = env();
    let b = put_build_scope(&e.build, "b.scope", "501\n");
    let a = put_build_scope(&e.build, "a.scope", "500\n");
    let c = put_build_scope(&e.build, "c.scope", "502\n");
    put_claude(&e, 300, 7000, Some(100));
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    match &reps[5].escalation {
        Some(EscalationReport::Killed { label }) => {
            assert!(label.contains("a.scope"), "{label}");
        }
        other => panic!("Killed を期待: {other:?}"),
    }
    assert_eq!(kill_file(&a), "1");
    assert_eq!(kill_file(&b), "0", "1 tick で kill するのは 1 対象だけ");
    assert_eq!(kill_file(&c), "0");
    assert!(act.kills.is_empty(), "Claude は殺さない: {:?}", act.kills);
    // 直後の tick でも（履歴クリア済みなので）追加の kill はしない。
    tick_at(&mut m, &e, &mut act, 144, 95.0);
    assert_eq!(kill_file(&b), "0");
    assert_eq!(kill_file(&c), "0");
}

// ------------------------------------------------------------ 8. NoTarget でも履歴を保持

#[test]
fn x08_no_target_keeps_history_and_fires_when_candidate_appears() {
    let e = env();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(reps[5].escalation, Some(EscalationReport::NoTarget));
    assert!(reps[5].errors.is_empty(), "{:?}", reps[5]);
    // 候補が現れた最初の tick で即発火（履歴は捨てられていない）。
    put_claude(&e, 300, 7000, Some(100));
    let r = tick_at(&mut m, &e, &mut act, 144, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{r:?}"
    );
    assert_eq!(act.kills, vec![term(300, 7000)]);
}

// ------------------------------------------------------------ 9. pending 中は新規 escalation しない

#[test]
fn x09_no_new_escalation_while_term_pending() {
    let e = env();
    put_claude(&e, 300, 7000, Some(200));
    put_claude(&e, 301, 7001, Some(100));
    let mut m = Monitor::start(cfg_grace(&e, 1000)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{:?}",
        reps[5]
    );
    // 300 が消える（猶予は長いので pending は残る）。履歴は再び持続高負荷になる。
    std::fs::remove_dir_all(e.proc.join("300")).unwrap();
    for i in 0..8u64 {
        let r = tick_at(&mut m, &e, &mut act, 144 + i * 24, 95.0);
        assert!(
            !matches!(
                r.escalation,
                Some(EscalationReport::TermSent { .. } | EscalationReport::Killed { .. })
            ),
            "pending 中に別対象へ kill した: {r:?}"
        );
    }
    assert_eq!(act.kills, vec![term(300, 7000)], "301 に触れていない");
}

// ------------------------------------------------------------ 10. sessions json の pid 食い違い

#[test]
fn x10_session_json_pid_field_matching_file_name_is_candidate() {
    let e = env();
    put_proc(&e.proc, 300, "claude", 7000, Some(100));
    put_session_raw(&e.sessions, 300, 300, "sid-300", "\"7000\"");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 })
    );
}

#[test]
#[ignore = "RED: sessions/<pid>.json の pid フィールドがファイル名の pid と食い違っても候補にしてしまう（parse_session_json は pid を読まない）。別人のセッションの json を根拠に kill しうる"]
fn x10b_session_json_pid_field_mismatching_file_name_is_not_candidate() {
    let e = env();
    put_proc(&e.proc, 300, "claude", 7000, Some(100));
    // ファイル名は 300、中身は pid 999（procStart は 300 のものと一致してしまっている）。
    put_session_raw(&e.sessions, 300, 999, "sid-of-999", "\"7000\"");
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert!(
        act.kills.is_empty(),
        "食い違う json を根拠に kill した: {:?}",
        act.kills
    );
    assert_eq!(reps[5].escalation, Some(EscalationReport::NoTarget));
}

// ------------------------------------------------------------ 11. SIGSTOP 中の claude でも TERM→KILL

#[test]
fn x11_claude_in_stopped_set_still_gets_term_then_kill_and_pending_clears() {
    let e = env();
    put_proc_state(&e.proc, 300, "claude", 7000, Some(100), 'T'); // SIGSTOP 中
    put_session_raw(&e.sessions, 300, 300, "sid-300", "\"7000\"");
    std::fs::write(
        e.state.join("stopped.json"),
        serde_json::to_vec(&vec![Stopped::Pid {
            pid: 300,
            starttime: 7000,
        }])
        .unwrap(),
    )
    .unwrap();
    let mut m = Monitor::start(cfg(&e)).unwrap();
    let mut act = Flaky::default();
    let reps = run6(&mut m, &e, &mut act);
    assert_eq!(
        reps[5].escalation,
        Some(EscalationReport::TermSent { pid: 300 }),
        "{:?}",
        reps[5]
    );
    // 停止中は TERM が処理されず生存し続ける → 猶予後に KILL。
    let r = tick_at(&mut m, &e, &mut act, 131, 95.0);
    assert_eq!(
        r.escalation,
        Some(EscalationReport::KillSent { pid: 300 }),
        "{r:?}"
    );
    let n = act.kills.len();
    assert_eq!(&act.kills[..2], &[term(300, 7000), kill9(300, 7000)]);
    // pending は永久に残らない（KILL を繰り返さない）。
    for t in [140u64, 160, 200] {
        let r = tick_at(&mut m, &e, &mut act, t, 95.0);
        assert!(
            !matches!(r.escalation, Some(EscalationReport::KillSent { .. })),
            "{r:?}"
        );
    }
    assert_eq!(
        act.kills
            .iter()
            .filter(|(_, s)| *s == KillSignal::Kill)
            .count(),
        1,
        "KILL は 1 回だけ（n={n}）: {:?}",
        act.kills
    );
}

// ------------------------------------------------------------ 12. SysActuator の Scope kill

#[test]
fn x12_sys_actuator_scope_kill_writes_1_to_cgroup_kill() {
    let tmp = tempfile::tempdir().unwrap();
    let sc = put_build_scope(tmp.path(), "s.scope", "500\n");
    let mut act = SysActuator::default();
    for sig in [KillSignal::Term, KillSignal::Kill] {
        std::fs::write(sc.join("cgroup.kill"), "0\n").unwrap();
        act.kill(&KillTarget::Scope(sc.clone()), sig).unwrap();
        assert_eq!(kill_file(&sc), "1");
    }
}

#[test]
fn x12b_sys_actuator_scope_kill_unwritable_is_err_and_creates_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut act = SysActuator::default();
    // cgroup.kill が無い scope。
    let sc = put_build_scope(tmp.path(), "s.scope", "500\n");
    std::fs::remove_file(sc.join("cgroup.kill")).unwrap();
    assert!(act
        .kill(&KillTarget::Scope(sc.clone()), KillSignal::Kill)
        .is_err());
    assert!(!sc.join("cgroup.kill").exists(), "作ってはいけない");
    // scope ディレクトリ自体が無い。
    let nope = tmp.path().join("nope");
    assert!(act
        .kill(&KillTarget::Scope(nope.clone()), KillSignal::Kill)
        .is_err());
    assert!(!nope.exists());
    // cgroup.kill がディレクトリ。
    let sc2 = put_build_scope(tmp.path(), "d.scope", "500\n");
    std::fs::remove_file(sc2.join("cgroup.kill")).unwrap();
    std::fs::create_dir(sc2.join("cgroup.kill")).unwrap();
    assert!(act.kill(&KillTarget::Scope(sc2), KillSignal::Kill).is_err());
}
