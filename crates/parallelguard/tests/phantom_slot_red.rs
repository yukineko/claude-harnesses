//! RED: 終了印 (`"finished"`) の無い meta.json と、長時間更新されていない transcript (.jsonl) を持つ
//! slot は、持ち主 session が生きていても「稼働中」と数え続けられ、上限を永久に塞ぐ（幽霊 slot）。
//!
//! 観測された事実（再調査しない）:
//! - `ledger.rs` の `read_meta` は `finished` キーが無ければ `Observed::Running` を返す。
//! - `slot_alive` は owner pid が生きている間、`Running` の slot を回収しない。
//! - 実機では `agent-a6367bd7dbce0f22d.meta.json` に `finished` が無く、`.jsonl` は 10 時間前が最終
//!   書き込みで、live agent 一覧にも居ないのに、`稼働中 4 / 上限 1` で Agent 起動が拒否された。
//!
//! 期待する契約（実装者への要求）: meta に `finished` が無くても、対応する `agent-<id>.jsonl` の
//! mtime が idle 閾値（ここでは 2 時間を想定。テストは 10 時間前を使う）より古ければ、その slot は
//! 数えない。mtime が新しい（対照）ときは従来どおり数える。
//!
//! これは GATE クレートの欠陥の RED 再現であり、修正は含まない。

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use parallelguard::ledger::{Acquire, Admit, Ledger};
use std::fs::{self, File};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HOUR: u64 = 3600;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn req<'a>(id: &'a str) -> Acquire<'a> {
    Acquire {
        session_id: "S",
        tool_name: "Agent",
        tool_use_id: id,
        owner_pid: std::process::id(), // 持ち主は生きている
    }
}

/// session_dir/subagents に meta.json（`finished` 無し）と sibling .jsonl（mtime = now - age）を置く。
fn fixture(session_dir: &Path, agent_id: &str, tool_use_id: &str, jsonl_age_secs: u64) {
    let sub = session_dir.join("subagents");
    fs::create_dir_all(&sub).unwrap();
    fs::write(
        sub.join(format!("agent-{agent_id}.meta.json")),
        format!(r#"{{"agentType":"general-purpose","toolUseId":"{tool_use_id}"}}"#),
    )
    .unwrap();
    let jsonl = sub.join(format!("agent-{agent_id}.jsonl"));
    fs::write(&jsonl, "{}\n").unwrap();
    let f = File::options().write(true).open(&jsonl).unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(jsonl_age_secs))
        .unwrap();
}

/// limit=1 で slot を 1 つ取り（登録は 10 時間前）、いま 2 つ目を取りに行った結果を返す。
fn second_acquire(jsonl_age_secs: u64) -> Admit {
    let d = tempfile::tempdir().unwrap();
    let sd = d.path().join("session");
    fixture(&sd, "a6367bd7dbce0f22d", "t1", jsonl_age_secs);
    let l = Ledger::new(d.path().join("ledger"));
    let now = now_secs();
    assert_eq!(
        l.acquire_in(&req("t1"), Some(&sd), 1, now - 10 * HOUR),
        Admit::Allow,
        "前提: 最初の slot は通る"
    );
    l.acquire_in(&req("t2"), Some(&sd), 1, now)
}

#[test]
fn stale_transcript_without_finished_flag_is_not_counted() {
    // 対照: transcript が新しい slot は本当に稼働中なので、数えて拒否する。
    assert!(
        matches!(second_acquire(10), Admit::Deny(_)),
        "対照: .jsonl が新しい slot は数えられ、上限 1 で拒否されるはず"
    );
    // 本体: 10 時間更新の無い transcript は幽霊。数えず、取得は通るべき。
    assert_eq!(
        second_acquire(10 * HOUR),
        Admit::Allow,
        "finished 無し + .jsonl が 10 時間前の slot が数えられ続け、上限を塞いでいる（幽霊 slot）"
    );
}
