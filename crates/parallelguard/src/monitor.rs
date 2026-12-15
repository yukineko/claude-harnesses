//! W3 監視プロセス（pg-w3, ユーザー裁定 2026-12-10）の公開 API。
//!
//! 純粋ロジックと状態ファイル（W3a）に加え、実 Actuator（SIGSTOP/SIGCONT/cgroup freeze）・
//! 1 tick の監視ループ `Monitor`（W3b）を持つ。`main.rs` の `monitor` サブコマンドと
//! SessionStart 起動がこれを使う。kill escalation（W3c: 高負荷が続くと退避ノート後に BuildScope を
//! `cgroup.kill`、無ければ Claude を SIGTERM→猶予後 SIGKILL）もここにある。
//!
//! 判定不能（IO 失敗・パース不能・測れない値）は制限側に倒す。各関数の doc に方向を書く。

use crate::config::Thresholds;
use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// 監視プロセスの選出ロックの保持者（drop でロック解放）。
#[derive(Debug)]
pub struct LeaderGuard {
    _file: File,
}

/// `state_dir/monitor.lock` の排他ロックで singleton を選ぶ。
///
/// ロックファイルの中身は見ない（kernel advisory lock が真実。保持者が死ねば解放される）。
/// `state_dir` は作らない。開けない・ロックが `WouldBlock` 以外で失敗したら
/// `Undetermined`（空き＝リーダー不在とは読まない）。`WouldBlock` は `Known(None)`。
pub fn try_become_leader(state_dir: &Path) -> Determination<Option<LeaderGuard>> {
    let path = state_dir.join("monitor.lock");
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) => {
            return Determination::undetermined(format!(
                "monitor.lock を開けない（{}）: {e}",
                path.display()
            ))
        }
    };
    match file.try_lock() {
        Ok(()) => Determination::known(Some(LeaderGuard { _file: file })),
        Err(std::fs::TryLockError::WouldBlock) => Determination::known(None),
        Err(std::fs::TryLockError::Error(e)) => Determination::undetermined(format!(
            "monitor.lock のロックに失敗（{}）: {e}",
            path.display()
        )),
    }
}

/// PSI avg10 の三つ組。`None` は測れない。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PsiTriple {
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    pub io: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskEvent {
    None,
    Trigger,
    Resume,
}

pub(crate) const TRIGGER_IO: f64 = 60.0;
pub(crate) const CALM_BELOW: f64 = 20.0;
pub(crate) const CONSECUTIVE: u32 = 3;

/// ディスク起因の発火/再開を追跡する状態機械。
///
/// 発火: cpu・memory が測れて 20 未満、かつ io >= 60 が連続 3 サンプル。io が測れない
/// （`None`/NaN）は「過負荷」側に数える。cpu/memory が測れないときは発火しない
/// （disk 起因と断定できない）。停止中は再発火せず、io が測れて 20 未満の連続 3 サンプルで
/// `Resume`。測れない io は再開カウントを 0 に戻す（再開側は慎重＝停止を続ける）。
#[derive(Debug, Default)]
pub struct DiskTracker {
    stopped: bool,
    hot: u32,
    calm: u32,
}

fn below(v: Option<f64>, limit: f64) -> bool {
    matches!(v, Some(x) if x.is_finite() && x < limit)
}

impl DiskTracker {
    pub fn new() -> Self {
        DiskTracker::default()
    }

    /// 停止中として始める（監視を引き継いだとき、停止記録が残っている状態）。
    /// 熱い tick でも再発火せず、io が 20 未満の連続 3 サンプルで `Resume` する。
    pub fn new_stopped() -> Self {
        DiskTracker {
            stopped: true,
            ..DiskTracker::default()
        }
    }

    /// 既定閾値での [`DiskTracker::observe_with`]。
    pub fn observe(&mut self, s: &PsiTriple) -> DiskEvent {
        self.observe_with(s, &Thresholds::default())
    }

    /// `trigger_io` / `calm_below` / `consecutive` を実効値（`t`）で使う。
    pub fn observe_with(&mut self, s: &PsiTriple, t: &Thresholds) -> DiskEvent {
        if self.stopped {
            if below(s.io, t.calm_below) {
                self.calm += 1;
            } else {
                self.calm = 0;
            }
            if self.calm >= t.consecutive {
                self.stopped = false;
                self.calm = 0;
                self.hot = 0;
                return DiskEvent::Resume;
            }
            return DiskEvent::None;
        }
        let io_hot = match s.io {
            Some(x) if x.is_finite() => x >= t.trigger_io,
            _ => true,
        };
        if io_hot && below(s.cpu, t.calm_below) && below(s.memory, t.calm_below) {
            self.hot += 1;
        } else {
            self.hot = 0;
        }
        if self.hot >= t.consecutive {
            self.stopped = true;
            self.hot = 0;
            self.calm = 0;
            return DiskEvent::Trigger;
        }
        DiskEvent::None
    }
}

/// 診断用の vmstat サンプル。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagSample {
    pub pswpin: Option<u64>,
    pub pswpout: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    Memory,
    Disk,
}

/// swap の in/out が増えていれば `Memory`、それ以外は `Disk`。
/// 測れない（`None`）・減少（カウンタ巻き戻り）は memory と断定できないので `Disk`
/// （spec: 判定不能は disk 起因として扱う）。
pub fn classify(before: &DiagSample, after: &DiagSample) -> Cause {
    let grew = |b: Option<u64>, a: Option<u64>| matches!((b, a), (Some(b), Some(a)) if a > b);
    // 片方でも測れなければ Disk（測れた側の増加で Memory と断定しない）。
    let all_measured = [before.pswpin, before.pswpout, after.pswpin, after.pswpout]
        .iter()
        .all(Option::is_some);
    if all_measured && (grew(before.pswpin, after.pswpin) || grew(before.pswpout, after.pswpout)) {
        Cause::Memory
    } else {
        Cause::Disk
    }
}

/// 空きが総量の 10% 未満（ちょうど 10% は低くない）。測れない・総量 0 は「低い」側。
pub fn space_low(free_bytes: Option<u64>, total_bytes: Option<u64>) -> bool {
    match (free_bytes, total_bytes) {
        (Some(f), Some(t)) if t > 0 => u128::from(f) * 10 < u128::from(t),
        _ => true,
    }
}

/// 上位 IO プロセスの測定値。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcIo {
    pub pid: u32,
    pub comm: String,
    pub io_delta: Option<u64>,
}

/// 大文字小文字を区別しない前置一致（`Claude` / `SSHD` も保護する。止める側に倒さない）。
fn protected_comm(comm: &str) -> bool {
    let lower = comm.to_ascii_lowercase();
    ["claude", "init", "systemd", "tmux", "sshd"]
        .iter()
        .any(|p| lower.starts_with(p))
}

/// IO 差分の大きい順（同値は pid 昇順）に最大 `max` 件の pid を返す。
/// pid 1・`self_pid`・保護対象（claude/init/systemd/tmux/sshd の comm 前置一致）・
/// 測れない/0 の対象は選ばない（測れないものを止める根拠は無い）。
/// 同じ pid が複数回現れたら 1 回だけ返す（二重 stop・二重記録をしない）。どれか 1 つでも
/// 保護対象の comm なら、その pid は選ばない。
pub fn select_stop_targets(procs: &[ProcIo], self_pid: u32, max: usize) -> Vec<u32> {
    let protected: std::collections::HashSet<u32> = procs
        .iter()
        .filter(|p| protected_comm(&p.comm))
        .map(|p| p.pid)
        .collect();
    let mut c: Vec<(u64, u32)> = procs
        .iter()
        .filter(|p| p.pid != 1 && p.pid != self_pid && !protected.contains(&p.pid))
        .filter_map(|p| match p.io_delta {
            Some(d) if d > 0 => Some((d, p.pid)),
            _ => None,
        })
        .collect();
    c.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut seen = std::collections::HashSet::new();
    c.into_iter()
        .filter(|(_, pid)| seen.insert(*pid))
        .take(max)
        .map(|(_, pid)| pid)
        .collect()
}

/// 止めた対象（再開できる停止）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stopped {
    Scope(PathBuf),
    Pid { pid: u32, starttime: u64 },
}

/// 停止記録（`state_dir/stopped.json`）。停止した順に持つ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoppedSet(Vec<Stopped>);

impl StoppedSet {
    /// 無ければ `Known(空)`（まだ何も止めていない）。読めない・壊れているは `Undetermined`
    /// （空集合に潰すと「止めたものは無い」と読まれ、停止中のものが再開されない）。
    pub fn load(state_dir: &Path) -> Determination<StoppedSet> {
        let path = state_dir.join("stopped.json");
        match harness_core::boundary::read_to_string(&path) {
            Determination::Known(None) => Determination::known(StoppedSet::default()),
            Determination::Known(Some(t)) => match serde_json::from_str::<Vec<Stopped>>(&t) {
                Ok(v) => Determination::known(StoppedSet(v)),
                Err(e) => {
                    Determination::undetermined(format!("{} が壊れている: {e}", path.display()))
                }
            },
            Determination::Undetermined(u) => Determination::undetermined(format!(
                "{} を読めない: {}",
                path.display(),
                u.reason().as_str()
            )),
        }
    }

    pub fn push(&mut self, t: Stopped) {
        self.0.push(t);
    }

    /// tmp に書いて rename（途中で落ちても壊れた stopped.json を残さない）。
    pub fn save(&self, state_dir: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(&self.0)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let tmp = state_dir.join("stopped.json.tmp");
        let mut f = File::create(&tmp)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
        fs::rename(&tmp, state_dir.join("stopped.json"))
    }

    /// 停止した順の逆順。
    pub fn resume_order(&self) -> Vec<Stopped> {
        self.0.iter().rev().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub trait Actuator {
    fn stop(&mut self, t: &Stopped) -> io::Result<()>;
    fn resume(&mut self, t: &Stopped) -> io::Result<()>;
    /// W3c: kill escalation のシグナル送信。既定は未対応（Err = 制限側ではなく「送れなかった」）。
    ///
    /// # Errors
    /// 送れなかったとき。
    fn kill(&mut self, _t: &KillTarget, _sig: KillSignal) -> io::Result<()> {
        Err(io::Error::other("kill 未対応の Actuator"))
    }
}

/// kill 対象（W3c）。`Scope` は `cgroup.kill`、`Pid` はシグナル。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KillTarget {
    Scope(PathBuf),
    Pid { pid: u32, starttime: u64 },
}

/// kill シグナルの種類（W3c）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillSignal {
    Term,
    Kill,
}

/// 1 tick の escalation 結果（W3c）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EscalationReport {
    Killed { label: String },
    NoteFailedNotKilled,
    NoTarget,
    TermSent { pid: u32 },
    KillSent { pid: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RespondOutcome {
    NoteFailedNothingStopped,
    Stopped { stopped: usize, failed: usize },
}

/// 診断ノートを書き、書けたときだけ `targets` を順に止める。
/// ノートが書けなければ何も止めない。止めるのに失敗した対象は set に記録せず、残りは試す。
/// 呼び出し側は戻り後に `set.save` する責務を持つ。
pub fn respond_disk(
    note: &mut dyn FnMut() -> io::Result<PathBuf>,
    targets: &[Stopped],
    act: &mut dyn Actuator,
    set: &mut StoppedSet,
) -> RespondOutcome {
    if note().is_err() {
        return RespondOutcome::NoteFailedNothingStopped;
    }
    let (mut stopped, mut failed) = (0, 0);
    for t in targets {
        match act.stop(t) {
            Ok(()) => {
                set.push(t.clone());
                stopped += 1;
            }
            Err(_) => failed += 1,
        }
    }
    RespondOutcome::Stopped { stopped, failed }
}

/// `resumed`: 再開できた数 / `failed`: 失敗して set に残した数 /
/// `gone`: pid 不一致（もう存在しない）で再開せず set から除いた数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResumeOutcome {
    pub resumed: usize,
    pub failed: usize,
    pub gone: usize,
}

enum PidCheck {
    Match,
    /// 存在しない、または starttime が違う（pid 再利用）。
    Gone,
    /// 読めない・パース不能。
    Unknown,
}

fn check_pid(proc_root: &Path, pid: u32, starttime: u64) -> PidCheck {
    let path = proc_root.join(pid.to_string()).join("stat");
    match harness_core::boundary::read_to_string(&path) {
        Determination::Known(None) => PidCheck::Gone,
        Determination::Known(Some(t)) => {
            // comm は空白や ')' を含みうるので最後の ')' の後ろを読む。
            // ')' 直後の最初のフィールドが state（3 番目）、starttime は 22 番目 = 19 個目。
            let parsed = t
                .rfind(')')
                .and_then(|i| t[i + 1..].split_whitespace().nth(19))
                .and_then(|f| f.parse::<u64>().ok());
            match parsed {
                Some(st) if st == starttime => PidCheck::Match,
                Some(_) => PidCheck::Gone,
                None => PidCheck::Unknown,
            }
        }
        Determination::Undetermined(_) => PidCheck::Unknown,
    }
}

/// pid が記録時と同じプロセスか（starttime 一致）。不存在・不一致・読めない・
/// パース不能はすべて false（別プロセスへ SIGCONT しない側）。
pub fn pid_matches(proc_root: &Path, pid: u32, starttime: u64) -> bool {
    matches!(check_pid(proc_root, pid, starttime), PidCheck::Match)
}

/// 停止の逆順に再開する。再開失敗は set に残す（再試行）。pid が不存在/starttime 不一致は
/// 再開せず `gone` として除く。pid の確認自体ができない（読めない・パース不能）場合は
/// 「居ない」と断定できないので `failed` として set に残す（停止したまま忘れない）。
pub fn resume_all(act: &mut dyn Actuator, set: &mut StoppedSet, proc_root: &Path) -> ResumeOutcome {
    let mut out = ResumeOutcome {
        resumed: 0,
        failed: 0,
        gone: 0,
    };
    let mut keep_rev: Vec<Stopped> = Vec::new();
    for t in set.resume_order() {
        if let Stopped::Pid { pid, starttime } = &t {
            match check_pid(proc_root, *pid, *starttime) {
                PidCheck::Match => {}
                PidCheck::Gone => {
                    out.gone += 1;
                    continue;
                }
                PidCheck::Unknown => {
                    out.failed += 1;
                    keep_rev.push(t);
                    continue;
                }
            }
        }
        match act.resume(&t) {
            Ok(()) => out.resumed += 1,
            Err(_) => {
                out.failed += 1;
                keep_rev.push(t);
            }
        }
    }
    keep_rev.reverse();
    set.0 = keep_rev;
    out
}

// ------------------------------------------------------------------ W3b

use crate::cgroup::{self, FreezeAction, FreezeBand};
use crate::load;
use std::collections::{HashMap, VecDeque};
use std::path::Component;

/// 実 Actuator。`Scope` は cgroup freeze、`Pid` は `kill_bin -STOP/-CONT <pid>`。
/// kill は終了ステータスで判定する（非 0・起動不能・シグナル死は Err）。
#[derive(Debug, Clone)]
pub struct SysActuator {
    pub kill_bin: PathBuf,
}

impl Default for SysActuator {
    fn default() -> Self {
        SysActuator {
            kill_bin: PathBuf::from("/bin/kill"),
        }
    }
}

impl SysActuator {
    fn signal(&self, sig: &str, pid: u32) -> io::Result<()> {
        let mut cmd = std::process::Command::new(&self.kill_bin);
        cmd.arg(sig).arg(pid.to_string());
        match harness_core::boundary::run(&mut cmd) {
            Determination::Known(o) if o.code() == 0 => Ok(()),
            Determination::Known(o) => Err(io::Error::other(format!(
                "{} {sig} {pid} が終了コード {} で失敗",
                self.kill_bin.display(),
                o.code()
            ))),
            Determination::Undetermined(u) => Err(io::Error::other(format!(
                "{} {sig} {pid} の結果が判定不能: {}",
                self.kill_bin.display(),
                u.reason().as_str()
            ))),
        }
    }
}

impl Actuator for SysActuator {
    fn stop(&mut self, t: &Stopped) -> io::Result<()> {
        match t {
            Stopped::Scope(p) => cgroup::set_freeze(p, true),
            Stopped::Pid { pid, .. } => self.signal("-STOP", *pid),
        }
    }
    fn resume(&mut self, t: &Stopped) -> io::Result<()> {
        match t {
            Stopped::Scope(p) => cgroup::set_freeze(p, false),
            Stopped::Pid { pid, .. } => self.signal("-CONT", *pid),
        }
    }
    /// `Scope` は `cgroup.kill` に 1、`Pid` は `kill_bin -TERM|-KILL <pid>`。
    /// 終了ステータスで判定する（非 0・起動不能・判定不能は Err）。starttime の照合は
    /// 呼び出し側（`Monitor`）の責務で、ここでは見ない。
    fn kill(&mut self, t: &KillTarget, sig: KillSignal) -> io::Result<()> {
        match t {
            KillTarget::Scope(p) => cgroup::kill_scope(p),
            KillTarget::Pid { pid, .. } => self.signal(
                match sig {
                    KillSignal::Term => "-TERM",
                    KillSignal::Kill => "-KILL",
                },
                *pid,
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MonitorConfig {
    pub proc_root: PathBuf,
    pub build_root: PathBuf,
    pub state_dir: PathBuf,
    pub note_dir: PathBuf,
    pub self_pid: u32,
    pub max_pid_targets: usize,
    pub max_stop_secs: u64,
    pub cooldown_secs: u64,
    /// W3c: Claude Code の `sessions/<pid>.json` の置き場。
    pub sessions_dir: PathBuf,
    /// W3c: kill escalation の閾値。
    pub escalation: crate::escalation::EscalationPolicy,
    /// W3c: SIGTERM 後に SIGKILL へ進むまでの猶予（秒）。
    pub term_grace_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TickReport {
    pub memory_frozen: Vec<PathBuf>,
    pub memory_thawed: Vec<PathBuf>,
    pub disk_event: DiskEvent,
    pub cause: Option<Cause>,
    pub stopped: Vec<Stopped>,
    pub resumed: Vec<Stopped>,
    pub note: Option<PathBuf>,
    pub errors: Vec<String>,
    /// W3c: kill escalation の結果（無ければ None）。
    pub escalation: Option<EscalationReport>,
}

impl TickReport {
    fn empty() -> Self {
        TickReport {
            memory_frozen: Vec::new(),
            memory_thawed: Vec::new(),
            disk_event: DiskEvent::None,
            cause: None,
            stopped: Vec::new(),
            resumed: Vec::new(),
            note: None,
            errors: Vec::new(),
            escalation: None,
        }
    }
}

/// memory フローの帯（既存 spec: 60 で凍結、20 未満で解凍）。
const MEMORY_BAND: FreezeBand = FreezeBand {
    freeze_at: 60.0,
    thaw_below: 20.0,
};

/// `/proc/<pid>/stat` から (comm, starttime)。comm は最初の '(' と最後の ')' の間。
fn parse_stat(t: &str) -> Option<(String, u64)> {
    let l = t.find('(')?;
    let r = t.rfind(')')?;
    if r <= l {
        return None;
    }
    let st = t[r + 1..].split_whitespace().nth(19)?.parse::<u64>().ok()?;
    Some((t[l + 1..r].to_owned(), st))
}

/// `/proc/<pid>/io` の read_bytes + write_bytes。どちらかが読めなければ None。
fn parse_io_bytes(t: &str) -> Option<u64> {
    let get = |key: &str| {
        t.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    Some(get("read_bytes:")?.saturating_add(get("write_bytes:")?))
}

fn parse_vmstat(t: &str) -> DiagSample {
    let get = |key: &str| {
        t.lines()
            .find_map(|l| l.strip_prefix(key))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    DiagSample {
        pswpin: get("pswpin "),
        pswpout: get("pswpout "),
    }
}

/// 数字だけのディレクトリ名（pid）を列挙する。読めなければ `None`。
fn list_pids(proc_root: &Path) -> Option<Vec<u32>> {
    match harness_core::boundary::read_dir_entries_checked(proc_root) {
        Determination::Known(Some(v)) => Some(
            v.iter()
                .filter_map(|p| match p.components().next_back() {
                    Some(Component::Normal(n)) => n.to_str()?.parse::<u32>().ok(),
                    _ => None,
                })
                .collect(),
        ),
        _ => None,
    }
}

/// `claude` の comm（大文字小文字を区別しない前置一致）を持つプロセスが居るか。
/// `/proc` を読めない・列挙できないときは「居る」（監視を止めない側）。
#[must_use]
pub fn claude_present(proc_root: &Path) -> bool {
    let Some(pids) = list_pids(proc_root) else {
        return true;
    };
    pids.iter().any(|pid| {
        let path = proc_root.join(pid.to_string()).join("stat");
        match harness_core::boundary::read_to_string(&path) {
            Determination::Known(Some(t)) => {
                parse_stat(&t).is_some_and(|(c, _)| c.to_ascii_lowercase().starts_with("claude"))
            }
            // 読めない pid は claude でないと断定できない。
            Determination::Undetermined(_) => true,
            Determination::Known(None) => false,
        }
    })
}

#[derive(Debug, Clone, Copy)]
struct PendingTerm {
    pid: u32,
    starttime: u64,
    deadline: u64,
}

#[derive(Debug)]
pub struct Monitor {
    cfg: MonitorConfig,
    set: StoppedSet,
    tracker: DiskTracker,
    /// 停止を始めた時刻。引き継いだ停止は最初の tick の時刻で数え始める。
    stop_started: Option<u64>,
    cooldown_until: Option<u64>,
    /// 再開で失敗が残ったので毎 tick 再試行する。
    retry_resume: bool,
    diag: VecDeque<DiagSample>,
    /// W3c: (時刻, 3 PSI の最大。どれかが測れなければ None)。kill 後はクリア。
    hist: Vec<(u64, Option<f64>)>,
    /// W3c: SIGTERM 済みで SIGKILL 判定待ちの Claude セッション。
    pending_term: Option<PendingTerm>,
    prev_io: HashMap<u32, u64>,
    procs: Vec<(ProcIo, u64)>,
}

impl Monitor {
    /// # Errors
    /// 停止記録が読めない・壊れているとき（空として始めると停止中のものを再開できない）。
    pub fn start(cfg: MonitorConfig) -> Result<Monitor, String> {
        let set = match StoppedSet::load(&cfg.state_dir) {
            Determination::Known(s) => s,
            Determination::Undetermined(u) => {
                return Err(format!("停止記録が判定不能: {}", u.reason().as_str()))
            }
        };
        let tracker = if set.is_empty() {
            DiskTracker::new()
        } else {
            DiskTracker::new_stopped()
        };
        Ok(Monitor {
            cfg,
            set,
            tracker,
            stop_started: None,
            cooldown_until: None,
            retry_resume: false,
            diag: VecDeque::new(),
            hist: Vec::new(),
            pending_term: None,
            prev_io: HashMap::new(),
            procs: Vec::new(),
        })
    }

    /// 停止記録が空か（CLI の idle 終了判定に使う）。
    #[must_use]
    pub fn stopped_is_empty(&self) -> bool {
        self.set.is_empty()
    }

    fn list_scopes(&self) -> Result<Vec<PathBuf>, String> {
        let root = &self.cfg.build_root;
        match harness_core::boundary::read_dir_entries_checked(root) {
            Determination::Known(Some(v)) => {
                let mut out: Vec<PathBuf> = v
                    .into_iter()
                    .filter(|p| p.is_dir() && p.join("cgroup.freeze").exists())
                    .collect();
                out.sort();
                Ok(out)
            }
            Determination::Known(None) => Err(format!("build cgroup {} が無い", root.display())),
            Determination::Undetermined(u) => Err(format!(
                "build cgroup {} を列挙できない: {}",
                root.display(),
                u.reason().as_str()
            )),
        }
    }

    fn recorded(&self, scope: &Path) -> bool {
        self.set
            .0
            .iter()
            .any(|s| matches!(s, Stopped::Scope(p) if p == scope))
    }

    /// memory フロー。停止記録にある scope（disk フローが止めた）は触らない。
    /// 解凍は IO が逼迫していない（測れて 60 未満）ときだけ（IO 逼迫中の解凍は
    /// disk を悪化させる。測れないは逼迫側）。
    fn memory_flow(
        &self,
        mem: Option<f64>,
        io: Option<f64>,
        trigger_io: f64,
        rep: &mut TickReport,
    ) {
        let scopes = match self.list_scopes() {
            Ok(v) => v,
            Err(e) => {
                rep.errors.push(e);
                return;
            }
        };
        let io_hot = !below(io, trigger_io);
        for sc in scopes {
            if self.recorded(&sc) {
                continue;
            }
            let frozen = match cgroup::is_frozen(&sc) {
                Ok(f) => f,
                Err(e) => {
                    rep.errors.push(format!("{}: {e}", sc.display()));
                    continue;
                }
            };
            match cgroup::decide_freeze(mem, frozen, &MEMORY_BAND) {
                FreezeAction::Freeze => match cgroup::set_freeze(&sc, true) {
                    Ok(()) => rep.memory_frozen.push(sc),
                    Err(e) => rep
                        .errors
                        .push(format!("{} を凍結できない: {e}", sc.display())),
                },
                FreezeAction::Thaw if !io_hot => match cgroup::set_freeze(&sc, false) {
                    Ok(()) => rep.memory_thawed.push(sc),
                    Err(e) => rep
                        .errors
                        .push(format!("{} を解凍できない: {e}", sc.display())),
                },
                _ => {}
            }
        }
    }

    /// 上位 IO の候補を測る（IO が逼迫していて停止中でも cooldown 中でもないときだけ）。
    /// stat（comm・starttime）か io が読めない pid は候補に入れない。
    fn scan_procs(&mut self, rep: &mut TickReport) {
        self.procs.clear();
        let Some(pids) = list_pids(&self.cfg.proc_root) else {
            rep.errors.push(format!(
                "{} を列挙できない（IO 上位を選べない）",
                self.cfg.proc_root.display()
            ));
            self.prev_io.clear();
            return;
        };
        let mut cur = HashMap::new();
        for pid in pids {
            let dir = self.cfg.proc_root.join(pid.to_string());
            let Determination::Known(Some(stat)) =
                harness_core::boundary::read_to_string(&dir.join("stat"))
            else {
                continue;
            };
            let Some((comm, starttime)) = parse_stat(&stat) else {
                continue;
            };
            let Determination::Known(Some(io_txt)) =
                harness_core::boundary::read_to_string(&dir.join("io"))
            else {
                continue;
            };
            let Some(total) = parse_io_bytes(&io_txt) else {
                continue;
            };
            let delta = self.prev_io.get(&pid).map(|p| total.saturating_sub(*p));
            cur.insert(pid, total);
            self.procs.push((
                ProcIo {
                    pid,
                    comm,
                    io_delta: delta,
                },
                starttime,
            ));
        }
        self.prev_io = cur;
    }

    fn write_note(
        &self,
        now: u64,
        psi: &PsiTriple,
        before: &DiagSample,
        after: &DiagSample,
        cause: Cause,
        targets: &[Stopped],
    ) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.cfg.note_dir)?;
        let path = self.cfg.note_dir.join(format!("disk-overload-{now}.md"));
        let f = |v: Option<f64>| v.map_or_else(|| "unknown".to_owned(), |x| format!("{x:.2}"));
        let g = |v: Option<u64>| v.map_or_else(|| "unknown".to_owned(), |x| x.to_string());
        let mut t = format!(
            "# disk 起因の過負荷（監視プロセスの診断ノート）\n\n時刻(epoch秒): {now}\n分類: {cause:?}\n\n\
             ## PSI some avg10\n- cpu: {}\n- memory: {}\n- io: {}\n\n\
             ## vmstat（前 -> 後）\n- pswpin: {} -> {}\n- pswpout: {} -> {}\n\n\
             ## 容量\n未測定（W3b は statvfs を実装していない。容量逼迫かどうかは判定していない）\n\n\
             ## 止める対象\n",
            f(psi.cpu),
            f(psi.memory),
            f(psi.io),
            g(before.pswpin),
            g(after.pswpin),
            g(before.pswpout),
            g(after.pswpout),
        );
        if targets.is_empty() {
            t.push_str("（なし）\n");
        }
        for s in targets {
            match s {
                Stopped::Scope(p) => t.push_str(&format!("- scope {}\n", p.display())),
                Stopped::Pid { pid, starttime } => {
                    let comm = self
                        .procs
                        .iter()
                        .find(|(p, _)| p.pid == *pid)
                        .map_or("?", |(p, _)| p.comm.as_str());
                    t.push_str(&format!("- pid {pid} ({comm}) starttime={starttime}\n"));
                }
            }
        }
        fs::write(&path, t)?;
        Ok(path)
    }

    fn do_resume(&mut self, act: &mut dyn Actuator, rep: &mut TickReport) {
        let before: Vec<Stopped> = self.set.0.clone();
        let gone: Vec<bool> = before
            .iter()
            .map(|s| match s {
                Stopped::Pid { pid, starttime } => {
                    !pid_matches(&self.cfg.proc_root, *pid, *starttime)
                }
                Stopped::Scope(_) => false,
            })
            .collect();
        let out = resume_all(act, &mut self.set, &self.cfg.proc_root);
        if let Err(e) = self.set.save(&self.cfg.state_dir) {
            rep.errors.push(format!("停止記録を保存できない: {e}"));
        }
        for (s, g) in before.into_iter().zip(gone) {
            if !g && !self.set.0.contains(&s) {
                rep.resumed.push(s);
            }
        }
        if out.failed > 0 {
            rep.errors
                .push(format!("{} 件を再開できず記録に残した", out.failed));
        }
        self.retry_resume = !self.set.is_empty();
        if self.set.is_empty() {
            self.stop_started = None;
        }
    }

    fn on_trigger(
        &mut self,
        now: u64,
        act: &mut dyn Actuator,
        psi: &PsiTriple,
        before: DiagSample,
        after: DiagSample,
        rep: &mut TickReport,
    ) {
        let cause = classify(&before, &after);
        rep.cause = Some(cause);
        if cause == Cause::Memory {
            // memory 起因は memory フローの担当。何も止めず、再評価に戻す。
            self.tracker = DiskTracker::new();
            return;
        }
        let mut targets: Vec<Stopped> = Vec::new();
        match self.list_scopes() {
            Ok(scopes) => {
                for sc in scopes {
                    // 凍結済みは対象外。凍結状態が読めない scope は止める側に倒す。
                    if !matches!(cgroup::is_frozen(&sc), Ok(true)) {
                        targets.push(Stopped::Scope(sc));
                    }
                }
            }
            Err(e) => rep.errors.push(e),
        }
        let infos: Vec<ProcIo> = self.procs.iter().map(|(p, _)| p.clone()).collect();
        for pid in select_stop_targets(&infos, self.cfg.self_pid, self.cfg.max_pid_targets) {
            if let Some((_, st)) = self.procs.iter().find(|(p, _)| p.pid == pid) {
                targets.push(Stopped::Pid {
                    pid,
                    starttime: *st,
                });
            }
        }
        match self.write_note(now, psi, &before, &after, cause, &targets) {
            Ok(p) => rep.note = Some(p),
            Err(e) => {
                rep.errors
                    .push(format!("診断ノートを書けない（何も止めない）: {e}"));
                self.tracker = DiskTracker::new();
                return;
            }
        }
        for t in targets {
            // 記録してから止める（止めた直後に落ちても、止めたものが記録に残る）。
            self.set.push(t.clone());
            if let Err(e) = self.set.save(&self.cfg.state_dir) {
                self.set.0.pop();
                rep.errors
                    .push(format!("停止記録を保存できないので止めない: {e}"));
                continue;
            }
            match act.stop(&t) {
                Ok(()) => rep.stopped.push(t),
                Err(e) => {
                    self.set.0.pop();
                    if let Err(se) = self.set.save(&self.cfg.state_dir) {
                        rep.errors.push(format!("停止記録を戻せない: {se}"));
                    }
                    rep.errors.push(format!("{t:?} を止められない: {e}"));
                }
            }
        }
        if rep.stopped.is_empty() {
            self.tracker = DiskTracker::new();
        } else {
            self.stop_started = Some(now);
        }
    }

    fn disk_flow(
        &mut self,
        now: u64,
        act: &mut dyn Actuator,
        psi: &PsiTriple,
        diag: (DiagSample, DiagSample),
        thr: &Thresholds,
        rep: &mut TickReport,
    ) {
        if !self.set.is_empty() {
            let started = *self.stop_started.get_or_insert(now);
            if now.saturating_sub(started) >= self.cfg.max_stop_secs {
                // 上限: IO が下がっていなくても再開し、cooldown 中は再停止しない。
                self.do_resume(act, rep);
                self.tracker = DiskTracker::new();
                self.cooldown_until = Some(now.saturating_add(self.cfg.cooldown_secs));
                return;
            }
        }
        if self.cooldown_until.is_some_and(|t| now < t) {
            return;
        }
        if self.retry_resume {
            self.do_resume(act, rep);
        }
        let event = self.tracker.observe_with(psi, thr);
        rep.disk_event = event;
        match event {
            DiskEvent::None => {}
            DiskEvent::Resume => self.do_resume(act, rep),
            DiskEvent::Trigger => self.on_trigger(now, act, psi, diag.0, diag.1, rep),
        }
    }

    pub fn tick(&mut self, now_secs: u64, act: &mut dyn Actuator) -> TickReport {
        let mut rep = TickReport::empty();
        // 毎 tick 読み直す（再起動不要）。壊れていれば既定値で測定・減速を続け、
        // `config: ERROR` を errors に残す（kill / freeze の閾値は設定対象外）。
        let thr = match crate::config::load() {
            Ok(l) => l.thresholds,
            Err(e) => {
                rep.errors
                    .push(format!("config: ERROR {e}（monitor は既定閾値で継続）"));
                Thresholds::default()
            }
        };
        let s = load::sample_from_proc(&self.cfg.proc_root, None);
        let psi = PsiTriple {
            cpu: s.cpu_some_avg10,
            memory: s.memory_some_avg10,
            io: s.io_some_avg10,
        };
        let vm_path = self.cfg.proc_root.join("vmstat");
        let after = match harness_core::boundary::read_to_string(&vm_path) {
            Determination::Known(Some(t)) => parse_vmstat(&t),
            // 無い・読めない: 測れない（classify が Disk に倒す）。
            _ => DiagSample {
                pswpin: None,
                pswpout: None,
            },
        };
        let before = self.diag.front().copied().unwrap_or(after);
        self.diag.push_back(after);
        while self.diag.len() > 3 {
            self.diag.pop_front();
        }

        self.memory_flow(psi.memory, psi.io, thr.trigger_io, &mut rep);

        let calm_for_scan =
            self.set.is_empty() && !self.cooldown_until.is_some_and(|t| now_secs < t);
        if calm_for_scan && !below(psi.io, thr.trigger_io) {
            self.scan_procs(&mut rep);
        } else {
            self.procs.clear();
            self.prev_io.clear();
        }
        self.disk_flow(now_secs, act, &psi, (before, after), &thr, &mut rep);
        self.escalation_flow(now_secs, &psi, act, &mut rep);
        rep
    }
}

// ------------------------------------------------------------------ W3c

use crate::escalation::{
    default_selector, escalate_if_needed, write_rescue_note, Candidate, CandidateKind, Outcome,
    RescueSnapshot,
};
use std::cell::Cell;

/// 候補に付随する実行情報（`Candidate` と同じ添字で並べる）。
#[derive(Debug, Clone)]
enum CandMeta {
    Scope(PathBuf),
    Claude {
        pid: u32,
        starttime: u64,
        session_id: String,
        cwd: String,
    },
}

/// `sessions/<pid>.json` から (sessionId, cwd, procStart)。足りない・壊れているなら None。
/// `expected_pid`（ファイル名の pid）と json の `pid` が一致しなければ None。`pid` が無い・
/// 数値でないものも None（誰のセッションか確かめられない記録を kill の根拠にしない）。
fn parse_session_json(t: &str, expected_pid: u32) -> Option<(String, String, String)> {
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    if v.get("pid")?.as_u64()? != u64::from(expected_pid) {
        return None;
    }
    let s = |k: &str| v.get(k)?.as_str().map(str::to_owned);
    let proc_start = match v.get("procStart")? {
        serde_json::Value::String(x) => x.clone(),
        serde_json::Value::Number(n) => n.to_string(),
        _ => return None,
    };
    Some((s("sessionId")?, s("cwd")?, proc_start))
}

/// `/proc/<pid>/status` の VmRSS（kB）。読めない・パース不能は None
/// （0 に潰さない。候補順では最後尾に置くが、候補からは外さない）。
fn vm_rss_kb(proc_root: &Path, pid: u32) -> Option<u64> {
    let path = proc_root.join(pid.to_string()).join("status");
    match harness_core::boundary::read_to_string(&path) {
        Determination::Known(Some(t)) => t
            .lines()
            .find_map(|l| l.strip_prefix("VmRSS:"))
            .and_then(|v| v.split_whitespace().next())
            .and_then(|n| n.parse::<u64>().ok()),
        _ => None,
    }
}

impl Monitor {
    /// SIGTERM 済みの Claude に対し、猶予後も同じ pid・同じ starttime なら SIGKILL。
    /// 消えた・starttime が変わった（pid 再利用）なら送らない。判定不能は送らず errors に残す。
    fn term_followup(&mut self, now: u64, act: &mut dyn Actuator, rep: &mut TickReport) {
        let Some(p) = self.pending_term else {
            return;
        };
        if now < p.deadline {
            return;
        }
        match check_pid(&self.cfg.proc_root, p.pid, p.starttime) {
            PidCheck::Gone => self.pending_term = None,
            PidCheck::Unknown => rep.errors.push(format!(
                "pid {} の生死を判定できないので SIGKILL しない（次の tick で再判定）",
                p.pid
            )),
            PidCheck::Match => match act.kill(
                &KillTarget::Pid {
                    pid: p.pid,
                    starttime: p.starttime,
                },
                KillSignal::Kill,
            ) {
                Ok(()) => {
                    self.pending_term = None;
                    rep.escalation = Some(EscalationReport::KillSent { pid: p.pid });
                }
                Err(e) => rep
                    .errors
                    .push(format!("pid {} への SIGKILL に失敗: {e}", p.pid)),
            },
        }
    }

    /// 候補を列挙する。BuildScope（空・読めない・自分/pid 1 だけの scope は除外）が先、
    /// 次に Claude（VmRSS 降順・同値は pid 昇順）。列挙できなかったものは errors に残す。
    fn candidates(&self, rep: &mut TickReport) -> (Vec<Candidate>, Vec<CandMeta>) {
        let mut cands = Vec::new();
        let mut metas = Vec::new();
        let excluded = |pid: u32| pid == 1 || pid == self.cfg.self_pid;
        match self.list_scopes() {
            Ok(scopes) => {
                for sc in scopes {
                    let procs = sc.join("cgroup.procs");
                    let text = match harness_core::boundary::read_to_string(&procs) {
                        Determination::Known(Some(t)) => t,
                        Determination::Known(None) => continue,
                        Determination::Undetermined(u) => {
                            rep.errors.push(format!(
                                "{} を読めないので候補にしない: {}",
                                procs.display(),
                                u.reason().as_str()
                            ));
                            continue;
                        }
                    };
                    let Some(first) = text.split_whitespace().next() else {
                        continue;
                    };
                    let Ok(pid) = first.parse::<u32>() else {
                        rep.errors.push(format!(
                            "{} の先頭が pid として読めないので候補にしない",
                            procs.display()
                        ));
                        continue;
                    };
                    if excluded(pid) {
                        continue;
                    }
                    cands.push(Candidate {
                        pid,
                        kind: CandidateKind::BuildScope,
                        label: sc.display().to_string(),
                    });
                    metas.push(CandMeta::Scope(sc));
                }
            }
            Err(e) => {
                if !rep.errors.contains(&e) {
                    rep.errors.push(e);
                }
            }
        }
        let Some(mut pids) = list_pids(&self.cfg.proc_root) else {
            rep.errors
                .push("/proc を列挙できないので Claude 候補を作れない".to_owned());
            return (cands, metas);
        };
        pids.sort_unstable();
        let mut claudes: Vec<(Option<u64>, u32, CandMeta)> = Vec::new();
        for pid in pids {
            if excluded(pid) {
                continue;
            }
            let stat = self.cfg.proc_root.join(pid.to_string()).join("stat");
            let (comm, starttime) = match harness_core::boundary::read_to_string(&stat) {
                Determination::Known(Some(t)) => match parse_stat(&t) {
                    Some(x) => x,
                    None => continue,
                },
                Determination::Known(None) => continue,
                Determination::Undetermined(_) => {
                    rep.errors
                        .push(format!("pid {pid} の stat を読めないので候補にしない"));
                    continue;
                }
            };
            if !comm.to_ascii_lowercase().starts_with("claude") {
                continue;
            }
            let sj = self.cfg.sessions_dir.join(format!("{pid}.json"));
            let Determination::Known(Some(text)) = harness_core::boundary::read_to_string(&sj)
            else {
                continue;
            };
            let Some((session_id, cwd, proc_start)) = parse_session_json(&text, pid) else {
                continue;
            };
            if proc_start.trim().parse::<u64>().ok() != Some(starttime) {
                continue;
            }
            claudes.push((
                vm_rss_kb(&self.cfg.proc_root, pid),
                pid,
                CandMeta::Claude {
                    pid,
                    starttime,
                    session_id,
                    cwd,
                },
            ));
        }
        claudes.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (_, pid, meta) in claudes {
            cands.push(Candidate {
                pid,
                kind: CandidateKind::ClaudeSession,
                label: format!("claude pid {pid}"),
            });
            metas.push(meta);
        }
        (cands, metas)
    }

    /// kill escalation（W3c）。PSI（3 値の最大）の履歴が高負荷を継続していれば、
    /// 対象を選び、退避ノートを書けたときだけ kill する。判定不能（測れない値・列挙失敗・
    /// 書けない・送れない）は kill せず errors に残す。
    fn escalation_flow(
        &mut self,
        now: u64,
        psi: &PsiTriple,
        act: &mut dyn Actuator,
        rep: &mut TickReport,
    ) {
        self.term_followup(now, act, rep);
        let max = match (psi.cpu, psi.memory, psi.io) {
            (Some(a), Some(b), Some(c)) if !(a.is_nan() || b.is_nan() || c.is_nan()) => {
                Some(a.max(b).max(c))
            }
            _ => None,
        };
        if self.hist.last().is_some_and(|(t, _)| *t > now) {
            self.hist.clear();
        }
        self.hist.push((now, max));
        let keep_from = now.saturating_sub(self.cfg.escalation.sustained_secs.saturating_mul(2));
        self.hist.retain(|(t, _)| *t >= keep_from);
        let policy = self.cfg.escalation;
        if !crate::escalation::should_escalate(&self.hist, &policy) {
            return;
        }
        if self.pending_term.is_some() {
            return;
        }
        let (cands, metas) = self.candidates(rep);
        let hist = self.hist.clone();
        let window_start = now.saturating_sub(policy.sustained_secs);
        let chosen: Cell<Option<usize>> = Cell::new(None);
        let termed: Cell<Option<(u32, u64)>> = Cell::new(None);
        let selector = |c: &[Candidate]| {
            let i = default_selector(c);
            chosen.set(i);
            i
        };
        let note_dir = self.cfg.note_dir.clone();
        let proc_root = self.cfg.proc_root.clone();
        let mut note = |c: &Candidate| -> io::Result<()> {
            let (session_id, cwd) = match chosen.get().and_then(|i| metas.get(i)) {
                Some(CandMeta::Claude {
                    session_id, cwd, ..
                }) => (session_id.clone(), cwd.clone()),
                _ => ("-".to_owned(), "-".to_owned()),
            };
            write_rescue_note(
                &note_dir,
                &RescueSnapshot {
                    session_id,
                    target_label: c.label.clone(),
                    cwd,
                    taken_at: now,
                    pressure_history: hist
                        .iter()
                        .filter(|(t, _)| *t >= window_start)
                        .filter_map(|(t, v)| v.map(|x| (*t, x)))
                        .collect(),
                },
            )
            .map(|_| ())
        };
        let mut kill = |_c: &Candidate| -> io::Result<()> {
            match chosen.get().and_then(|i| metas.get(i)) {
                Some(CandMeta::Scope(p)) => cgroup::kill_scope(p),
                Some(CandMeta::Claude { pid, starttime, .. }) => {
                    if !pid_matches(&proc_root, *pid, *starttime) {
                        return Err(io::Error::other(
                            "SIGTERM 直前に pid の同一性を確認できない",
                        ));
                    }
                    act.kill(
                        &KillTarget::Pid {
                            pid: *pid,
                            starttime: *starttime,
                        },
                        KillSignal::Term,
                    )?;
                    termed.set(Some((*pid, *starttime)));
                    Ok(())
                }
                None => Err(io::Error::other("選択された候補の実行情報が無い")),
            }
        };
        let outcome = escalate_if_needed(&hist, &policy, &cands, &selector, &mut note, &mut kill);
        match outcome {
            Outcome::NotNeeded => {}
            Outcome::NoTarget => rep.escalation = Some(EscalationReport::NoTarget),
            Outcome::NoteFailedNotKilled(m) => {
                rep.errors.push(m);
                rep.escalation = Some(EscalationReport::NoteFailedNotKilled);
            }
            Outcome::KillFailed(m) => rep.errors.push(m),
            Outcome::Killed(pid) => {
                self.hist.clear();
                if let Some((pid, starttime)) = termed.get() {
                    self.pending_term = Some(PendingTerm {
                        pid,
                        starttime,
                        deadline: now.saturating_add(self.cfg.term_grace_secs),
                    });
                    rep.escalation = Some(EscalationReport::TermSent { pid });
                } else {
                    let label = chosen
                        .get()
                        .and_then(|i| cands.get(i))
                        .map_or_else(|| format!("scope pid {pid}"), |c| c.label.clone());
                    rep.escalation = Some(EscalationReport::Killed { label });
                }
            }
        }
    }
}
