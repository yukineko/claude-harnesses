//! W3 監視プロセス（pg-w3, ユーザー裁定 2026-12-10）の公開 API。
//!
//! 純粋ロジックと状態ファイルだけを持つ（W3a）。実 Actuator（SIGSTOP/SIGCONT/
//! cgroup freeze）と `main.rs` への配線は未実装（W3b）。
//!
//! 判定不能（IO 失敗・パース不能・測れない値）は制限側に倒す。各関数の doc に方向を書く。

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

const TRIGGER_IO: f64 = 60.0;
const CALM_BELOW: f64 = 20.0;
const CONSECUTIVE: u32 = 3;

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

    pub fn observe(&mut self, s: &PsiTriple) -> DiskEvent {
        if self.stopped {
            if below(s.io, CALM_BELOW) {
                self.calm += 1;
            } else {
                self.calm = 0;
            }
            if self.calm >= CONSECUTIVE {
                self.stopped = false;
                self.calm = 0;
                self.hot = 0;
                return DiskEvent::Resume;
            }
            return DiskEvent::None;
        }
        let io_hot = match s.io {
            Some(x) if x.is_finite() => x >= TRIGGER_IO,
            _ => true,
        };
        if io_hot && below(s.cpu, CALM_BELOW) && below(s.memory, CALM_BELOW) {
            self.hot += 1;
        } else {
            self.hot = 0;
        }
        if self.hot >= CONSECUTIVE {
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

// ------------------------------------------------------------------ W3b stubs
// RED テスト作成者が置いた誤値スタブ（実装ではない）。実装者が本物に置き換える。

/// 実 Actuator。`Scope` は cgroup freeze、`Pid` は `kill_bin -STOP/-CONT <pid>`。
#[derive(Debug, Clone)]
pub struct SysActuator {
    pub kill_bin: PathBuf,
}

impl Default for SysActuator {
    fn default() -> Self {
        SysActuator {
            kill_bin: PathBuf::from("/bin/false"), // スタブ: 誤値
        }
    }
}

impl Actuator for SysActuator {
    fn stop(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(()) // スタブ: 何もしないのに成功を返す（誤値）
    }
    fn resume(&mut self, _t: &Stopped) -> io::Result<()> {
        Ok(())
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
}

#[derive(Debug)]
pub struct Monitor {
    _cfg: MonitorConfig,
}

impl Monitor {
    /// # Errors
    /// 停止記録が判定不能のとき。
    pub fn start(cfg: MonitorConfig) -> Result<Monitor, String> {
        Ok(Monitor { _cfg: cfg }) // スタブ: 判定不能でも Ok（誤値）
    }

    pub fn tick(&mut self, _now_secs: u64, _act: &mut dyn Actuator) -> TickReport {
        TickReport {
            memory_frozen: Vec::new(),
            memory_thawed: Vec::new(),
            disk_event: DiskEvent::None,
            cause: None,
            stopped: Vec::new(),
            resumed: Vec::new(),
            note: None,
            errors: Vec::new(),
        }
    }
}
