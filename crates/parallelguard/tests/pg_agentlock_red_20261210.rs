//! RED(pg-agentlock): subagent の slot を「台帳」ではなく「lock」として扱い、実体を観測して判定する
//! （ユーザー裁定 2026-12-10「台帳をあてにせずprocessをみる。台帳ではなくlock扱いにする」）。
//!
//! # 背景（観測された事実）
//! Claude Code は SubagentStop hook を `hook_cancelled` にすることがあり、終わった agent の slot が
//! 台帳に残って上限を塞いだ。subagent は OS プロセスではないので、生死は
//! `<session_dir>/subagents/agent-<agentId>.meta.json`（実行中は `finished` キー無し、終了後は
//! `"finished": true`、`toolUseId` は起動した Agent ツール呼び出しの tool_use_id）で観測する。
//! `session_dir` は hook payload の `transcript_path`（`.../<session_id>.jsonl`）から `.jsonl` を除いたもの。
//!
//! # 契約（slot ごとの生存判定。数えるたびに適用）
//! 1. `owner_pid != 0` かつ死亡 → 解放。
//! 2. `toolUseId == slot.tool_use_id` の meta が `finished: true` → 解放
//!    （agent_id が分かっていれば `agent-<id>.meta.json` 直読み、不明なら subagents/ を走査）。
//! 3. 該当 meta がまだ無い: registered_at から 30 秒以内なら生存、超えたら解放（起動失敗とみなす）。
//! 4. meta はあるが `finished` 無し → 生存（停止した agent もここ。owner が生きている限り時間で解放しない）。
//! 5. meta が壊れている / 読めない / subagents/ が読めない → 生存（制限側）。1. の owner 死亡では解放。
//! 6. session_dir 未記録の slot は従来どおり owner と TTL。
//! 7. SubagentStop / PostToolUse による解放は早期解放の補助。それらが一切来なくても上記で解放される。
//!
//! # 提案 API
//! `Ledger::acquire_in(&req, session_dir: Option<&Path>, limit, now) -> Admit`。許可時に slot へ
//! `session_dir` を記録する（既存 `Acquire` を壊さないよう別メソッドにした。実装時に `Acquire` の
//! フィールドへ畳んでもよいが、その場合は本ファイルと既存テストを機械的に追従させること）。
//! 現状の `acquire_in` は `session_dir` を無視して `acquire` に委譲するだけのスタブ。
//! 回収は `acquire_in` / `live_count` / `session_boundary` が `now` を使って行う（`live_count(now)` は
//! slot に記録された session_dir を使う）。
//!
//! # 選んだ解釈（仕様の曖昧点）
//! - 「30 秒以内」は `now - registered_at <= 30` を生存とみなす想定だが、境界ちょうど(30)は固定しない
//!   （29 秒=生存、31 秒=解放のみ固定）。
//! - session_dir があり meta が `finished` 無しなら、TTL（6h）を超えても生存（lock 扱い。24h で固定）。
//! - `subagents/` ディレクトリがまだ存在しない（ENOENT）は「meta が無い」= 規則 3。
//!   存在するが読めない（ディレクトリでない等）は規則 5 = 生存。
//! - 壊れた meta が 1 つでもあれば、toolUseId を確かめられないので生存（時間経過でも解放しない）。
//! - `"finished": false` は「finished が無い」と同じ = 生存。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::ledger::{Acquire, Admit, Ledger};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const T0: u64 = 1_000_000;
const HOUR: u64 = 3600;

fn me() -> u32 {
    std::process::id()
}

fn dead_pid() -> u32 {
    let mut c = Command::new("true").stdout(Stdio::null()).spawn().unwrap();
    let pid = c.id();
    c.wait().unwrap();
    pid
}

fn req<'a>(id: &'a str) -> Acquire<'a> {
    Acquire {
        session_id: "s1",
        tool_name: "Agent",
        tool_use_id: id,
        owner_pid: me(),
    }
}

fn allowed(a: &Admit) -> bool {
    *a == Admit::Allow
}

fn denied(a: &Admit) -> bool {
    matches!(a, Admit::Deny(_))
}

fn ledger() -> (tempfile::TempDir, Ledger) {
    let d = tempfile::tempdir().unwrap();
    let l = Ledger::new(d.path().join("ledger"));
    (d, l)
}

fn session_dir() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

fn meta_path(sd: &Path, agent: &str) -> PathBuf {
    sd.join("subagents")
        .join(format!("agent-{agent}.meta.json"))
}

fn write_meta(sd: &Path, agent: &str, body: &str) {
    std::fs::create_dir_all(sd.join("subagents")).unwrap();
    std::fs::write(meta_path(sd, agent), body).unwrap();
}

fn meta_finished(tool_use_id: &str) -> String {
    format!(
        r#"{{"agentType":"general-purpose","toolUseId":"{tool_use_id}","requestShape":"background","finished":true}}"#
    )
}

fn meta_running(tool_use_id: &str) -> String {
    format!(
        r#"{{"agentType":"general-purpose","toolUseId":"{tool_use_id}","requestShape":"background"}}"#
    )
}

/// slot を session_dir 付きで 1 つ確保する（上限 4 で必ず通る）。
fn take(l: &Ledger, id: &str, sd: &Path, now: u64) {
    assert!(allowed(&l.acquire_in(&req(id), Some(sd), 4, now)));
}

// ───────────────────────── lib: 規則 2（finished meta）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn finished_meta_releases_slot_agent_id_unknown_scan() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    // agent_id は台帳に結び付いていない（bind_background 前）。ファイル名の agent id は台帳と無関係。
    write_meta(sd.path(), "zzz", &meta_finished("t1"));
    assert_eq!(
        l.live_count(T0 + 5).unwrap(),
        0,
        "toolUseId 走査で finished を見つけ解放"
    );
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn finished_meta_releases_slot_agent_id_known() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    l.bind_background("s1", "t1", "abc123").unwrap();
    write_meta(sd.path(), "abc123", &meta_finished("t1"));
    assert_eq!(l.live_count(T0 + 5).unwrap(), 0);
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn finished_meta_of_other_tool_use_id_does_not_release() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    write_meta(sd.path(), "other", &meta_finished("t-OTHER"));
    // 自分の meta はまだ無い（起動中の 30 秒以内）。他人の finished で解放してはいけない。
    assert_eq!(l.live_count(T0 + 10).unwrap(), 1);
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn other_finished_meta_does_not_release_my_running_slot_for_hours() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    write_meta(sd.path(), "mine", &meta_running("t1"));
    write_meta(sd.path(), "other", &meta_finished("t-OTHER"));
    assert_eq!(l.live_count(T0 + 5 * HOUR).unwrap(), 1);
}

// ───────────────────────── lib: 規則 3（meta がまだ無い）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn no_meta_within_30s_is_alive() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    assert_eq!(l.live_count(T0 + 29).unwrap(), 1, "起動中の lock");
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn no_meta_after_31s_is_released() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    assert_eq!(
        l.live_count(T0 + 31).unwrap(),
        0,
        "起動に失敗したとみなして解放"
    );
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn no_meta_and_missing_subagents_dir_follows_the_30s_rule() {
    // subagents/ ディレクトリ自体がまだ無い（起動直後）= 「meta が無い」と同じ。
    let (_d, l) = ledger();
    let sd = session_dir();
    assert!(!sd.path().join("subagents").exists());
    take(&l, "t1", sd.path(), T0);
    assert_eq!(l.live_count(T0 + 29).unwrap(), 1);
    assert_eq!(l.live_count(T0 + 31).unwrap(), 0);
}

// ───────────────────────── lib: 規則 4（finished 無し = 生存）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn running_meta_is_alive_for_a_day_while_owner_lives() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    write_meta(sd.path(), "a1", &meta_running("t1"));
    // 既定 TTL(6h) を大きく超えても、session_dir ありの running は lock として残る。
    assert_eq!(l.live_count(T0 + 24 * HOUR).unwrap(), 1);
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn finished_false_is_treated_as_running() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    write_meta(sd.path(), "a1", r#"{"toolUseId":"t1","finished":false}"#);
    assert_eq!(l.live_count(T0 + HOUR).unwrap(), 1);
}

// ───────────────────────── lib: 規則 5（壊れ / 読めない = 生存）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn corrupt_meta_is_alive() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    write_meta(sd.path(), "a1", "{not json at all");
    // 30 秒を過ぎても、読めない meta がある限り解放しない（制限側）。
    assert_eq!(l.live_count(T0 + HOUR).unwrap(), 1);
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn unreadable_subagents_dir_is_alive() {
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    // subagents がディレクトリではなく通常ファイル → read_dir が失敗する（root でも再現可能）。
    std::fs::write(sd.path().join("subagents"), "x").unwrap();
    assert_eq!(l.live_count(T0 + HOUR).unwrap(), 1);
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn corrupt_meta_does_not_survive_owner_death() {
    let (_d, l) = ledger();
    let sd = session_dir();
    let mut r = req("t1");
    r.owner_pid = dead_pid();
    // 死んだ owner の slot でも acquire 自体は通る（確保時点では生死を問わない既存挙動）。
    assert!(allowed(&l.acquire_in(&r, Some(sd.path()), 4, T0)));
    write_meta(sd.path(), "a1", "{broken");
    assert_eq!(l.live_count(T0 + 1).unwrap(), 0, "規則 1 は規則 5 に優先");
}

// ───────────────────────── lib: 規則 1（owner 死亡）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn dead_owner_releases_even_with_running_meta() {
    let (_d, l) = ledger();
    let sd = session_dir();
    let mut r = req("t1");
    r.owner_pid = dead_pid();
    assert!(allowed(&l.acquire_in(&r, Some(sd.path()), 4, T0)));
    write_meta(sd.path(), "a1", &meta_running("t1"));
    assert_eq!(l.live_count(T0 + 1).unwrap(), 0);
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn live_owner_with_running_meta_is_kept() {
    // 対照: 同じ構成で owner が生きていれば残る（owner 死亡の効果だけを分離する）。
    let (_d, l) = ledger();
    let sd = session_dir();
    take(&l, "t1", sd.path(), T0);
    write_meta(sd.path(), "a1", &meta_running("t1"));
    assert_eq!(l.live_count(T0 + 1).unwrap(), 1);
}

// ───────────────────────── lib: 規則 6（session_dir 無し = 従来どおり）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn without_session_dir_ttl_and_owner_still_apply() {
    let (_d, l) = ledger();
    assert!(allowed(&l.acquire_in(&req("t1"), None, 4, T0)));
    // 30 秒規則は session_dir の無い slot には適用されない（従来どおり owner と TTL のみ）。
    assert_eq!(l.live_count(T0 + 31).unwrap(), 1);
    assert_eq!(l.live_count(T0 + HOUR).unwrap(), 1);
    assert_eq!(
        l.live_count(T0 + 6 * HOUR + 1).unwrap(),
        0,
        "既定 TTL 6h で回収"
    );

    let (_d2, l2) = ledger();
    let mut r = req("t2");
    r.owner_pid = dead_pid();
    assert!(allowed(&l2.acquire_in(&r, None, 4, T0)));
    assert_eq!(
        l2.live_count(T0 + 1).unwrap(),
        0,
        "owner 死亡は従来どおり回収"
    );
}

// ───────────────────────── lib: 規則 7（SubagentStop 無しで枠が空く）─────────────────────────

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn slot_frees_without_any_subagent_stop_limit_one() {
    let (_d, l) = ledger();
    let sd = session_dir();
    assert!(allowed(&l.acquire_in(&req("t1"), Some(sd.path()), 1, T0)));
    // 上限 1: 起動中の lock が枠を塞ぐ。
    assert!(denied(&l.acquire_in(
        &req("t2"),
        Some(sd.path()),
        1,
        T0 + 5
    )));
    // running の間も塞ぐ。
    write_meta(sd.path(), "a1", &meta_running("t1"));
    assert!(denied(&l.acquire_in(
        &req("t2"),
        Some(sd.path()),
        1,
        T0 + HOUR
    )));
    // SubagentStop / PostToolUse は一度も呼ばない。meta が finished になっただけで枠が空く。
    write_meta(sd.path(), "a1", &meta_finished("t1"));
    assert!(allowed(&l.acquire_in(
        &req("t2"),
        Some(sd.path()),
        1,
        T0 + HOUR + 1
    )));
    assert_eq!(l.live_count(T0 + HOUR + 1).unwrap(), 1, "t2 だけが残る");
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn slot_frees_when_launch_never_produces_meta() {
    let (_d, l) = ledger();
    let sd = session_dir();
    assert!(allowed(&l.acquire_in(&req("t1"), Some(sd.path()), 1, T0)));
    assert!(denied(&l.acquire_in(
        &req("t2"),
        Some(sd.path()),
        1,
        T0 + 29
    )));
    assert!(allowed(&l.acquire_in(
        &req("t2"),
        Some(sd.path()),
        1,
        T0 + 31
    )));
}

// ───────────────────────── バイナリ（fake /proc + fake transcript dir）─────────────────────────

const BIN: &str = env!("CARGO_BIN_EXE_parallelguard");

fn psi(v: f64) -> String {
    format!(
        "some avg10={v:.2} avg60=0.08 avg300=0.51 total=356207756\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=1\n"
    )
}

fn fake_proc(dir: &Path, cpu: f64, mem_kib: u64) {
    std::fs::create_dir_all(dir.join("pressure")).unwrap();
    std::fs::write(dir.join("pressure/cpu"), psi(cpu)).unwrap();
    std::fs::write(dir.join("pressure/memory"), psi(0.0)).unwrap();
    std::fs::write(dir.join("pressure/io"), psi(0.0)).unwrap();
    std::fs::write(
        dir.join("meminfo"),
        format!("MemTotal:       8000000 kB\nMemAvailable:    {mem_kib} kB\n"),
    )
    .unwrap();
}

fn run(proc_root: &Path, state: &Path, sub: &str, body: &str) -> Output {
    let mut c = Command::new(BIN)
        .arg(sub)
        .env("PARALLELGUARD_PROC_ROOT", proc_root)
        .env("PARALLELGUARD_STATE_DIR", state)
        .env("PARALLELGUARD_CORES", "4")
        .env("PARALLELGUARD_WAIT_BUDGET_MS", "300")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    c.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    c.wait_with_output().unwrap()
}

fn pre(id: &str, transcript: Option<&Path>) -> String {
    let mut v = serde_json::json!({
        "session_id": "s1", "hook_event_name": "PreToolUse",
        "tool_name": "Agent", "tool_use_id": id, "tool_input": {"prompt": "x"},
    });
    if let Some(t) = transcript {
        v["transcript_path"] = t.to_string_lossy().to_string().into();
    }
    v.to_string()
}

fn is_deny(o: &Output) -> bool {
    let Ok(v) =
        serde_json::from_str::<serde_json::Value>(String::from_utf8_lossy(&o.stdout).trim())
    else {
        return false;
    };
    o.status.code() == Some(0) && v["hookSpecificOutput"]["permissionDecision"] == "deny"
}

fn is_allow(o: &Output) -> bool {
    o.status.code() == Some(0) && !is_deny(o)
}

/// 余裕 1 枠（cores=4, MemAvailable 3GiB, PSI 0）。transcript は `<root>/s1.jsonl`、
/// session_dir は `<root>/s1`。
struct Env {
    p: tempfile::TempDir,
    s: tempfile::TempDir,
    root: tempfile::TempDir,
}

fn env() -> Env {
    let p = tempfile::tempdir().unwrap();
    fake_proc(p.path(), 0.0, 3 * 1024 * 1024);
    Env {
        p,
        s: tempfile::tempdir().unwrap(),
        root: tempfile::tempdir().unwrap(),
    }
}

impl Env {
    fn transcript(&self) -> PathBuf {
        self.root.path().join("s1.jsonl")
    }
    fn sd(&self) -> PathBuf {
        self.root.path().join("s1")
    }
    fn gate(&self, id: &str, with_transcript: bool) -> Output {
        let t = self.transcript();
        run(
            self.p.path(),
            self.s.path(),
            "gate",
            &pre(id, with_transcript.then_some(t.as_path())),
        )
    }
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn bin_second_agent_is_denied_while_first_has_no_meta_yet() {
    let e = env();
    assert!(is_allow(&e.gate("t1", true)));
    let o = e.gate("t2", true);
    assert!(is_deny(&o), "起動中(30 秒以内)の lock が枠を塞ぐ: {o:?}");
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn bin_finished_meta_frees_slot_without_subagent_stop() {
    let e = env();
    assert!(is_allow(&e.gate("t1", true)));
    assert!(is_deny(&e.gate("t2", true)));
    // subagent-stop は送らない。fake の meta が finished になっただけで枠が空く。
    write_meta(&e.sd(), "X", &meta_finished("t1"));
    let o = e.gate("t2", true);
    assert!(is_allow(&o), "finished meta で解放されるべき: {o:?}");
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn bin_running_meta_keeps_slot_locked() {
    let e = env();
    assert!(is_allow(&e.gate("t1", true)));
    write_meta(&e.sd(), "X", &meta_running("t1"));
    let o = e.gate("t2", true);
    assert!(is_deny(&o), "finished の無い meta は実行中 = 生存: {o:?}");
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn bin_other_tool_use_id_finished_meta_does_not_free_slot() {
    let e = env();
    assert!(is_allow(&e.gate("t1", true)));
    write_meta(&e.sd(), "X", &meta_finished("t-OTHER"));
    assert!(is_deny(&e.gate("t2", true)));
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn bin_corrupt_meta_keeps_slot_locked() {
    let e = env();
    assert!(is_allow(&e.gate("t1", true)));
    write_meta(&e.sd(), "X", "{broken");
    assert!(is_deny(&e.gate("t2", true)));
}

#[test]
#[ignore = "RED(pg-agentlock): 実装待ち"]
fn bin_payload_without_transcript_path_keeps_legacy_behavior() {
    // 規則 6: transcript_path 無しの slot は従来どおり。panic も誤解放もしない。
    let e = env();
    assert!(is_allow(&e.gate("t1", false)));
    let o = e.gate("t2", false);
    assert!(is_deny(&o), "従来どおり上限 1 で 2 本目は deny: {o:?}");
    // 無関係な session_dir に finished meta があっても、session_dir 無しの slot は解放されない。
    write_meta(&e.sd(), "X", &meta_finished("t1"));
    assert!(is_deny(&e.gate("t2", false)));
    // 後続が transcript_path 付きでも、t1 の slot は session_dir 無しのまま（従来どおり）。
    assert!(is_deny(&e.gate("t3", true)));
}
