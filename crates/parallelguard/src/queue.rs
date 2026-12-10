//! セッション横断の FIFO 待ち行列（pg-fifo, ユーザー裁定 2026-12-10「FIFOでqueueでいい」）。
//!
//! 過負荷で deny されたセッションは列に並び、負荷が戻ったあとは先頭のセッションだけが通る
//! （早い者勝ちで飢えさせない）。列はディレクトリ 1 つ = マシン全体で共有（session_id 別には分けない）。
//!
//! - 位置は 0 始まり。同じ key の再 enqueue は位置を保ったまま `last_seen` だけ更新する。
//! - 読み書きのたびに回収する: `last_seen + ttl <= now`（ちょうど ttl で除去）と、
//!   死んだ持ち主（`owner_pid != 0` かつ `/proc/<pid>` が無い）。
//! - 列の IO 不能・破損・ロック取得不能は `Err`。**空列扱いにしない**（空列は「待ち無し = 通過」と
//!   読まれるので fail-open になる）。破損した状態ファイルは自動では捨てない。復旧は `queue.json` の手動削除。
//! - ファイル読みは `harness_core::boundary` 経由。

use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;
use std::thread::sleep;
use std::time::Duration;

/// 既定の ticket 寿命（秒）。待っている側は再試行のたびに `last_seen` を更新する。
pub const DEFAULT_TTL_SECS: u64 = 90;

const LOCK_ATTEMPTS: u32 = 200;
const LOCK_DELAY: Duration = Duration::from_millis(10);

/// 列の中での自分の番。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Turn {
    /// 列が空（待ち無し）。
    Empty,
    /// 先頭。
    Head,
    /// 先頭ではない。前に並んでいる人数（1 以上）。
    Behind(usize),
    /// 列は空でないが、この key は並んでいない。
    Absent,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct Ticket {
    key: String,
    owner_pid: u32,
    last_seen: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Doc {
    tickets: Vec<Ticket>,
}

struct Guard {
    _file: File,
}

/// 待ち行列（ディレクトリ 1 つ = マシン全体で共有）。
#[derive(Debug, Clone)]
pub struct Queue {
    dir: PathBuf,
    ttl_secs: u64,
}

impl Queue {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            ttl_secs: DEFAULT_TTL_SECS,
        }
    }

    /// ticket 寿命を差し替える。
    #[must_use]
    pub fn with_ttl(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = ttl_secs;
        self
    }

    fn doc_path(&self) -> PathBuf {
        self.dir.join("queue.json")
    }

    fn lock(&self) -> io::Result<Guard> {
        fs::create_dir_all(&self.dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.dir.join("queue.lock"))?;
        for _ in 0..LOCK_ATTEMPTS {
            match file.try_lock() {
                Ok(()) => return Ok(Guard { _file: file }),
                Err(std::fs::TryLockError::WouldBlock) => sleep(LOCK_DELAY),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
            }
        }
        Err(io::Error::other(
            "queue lock を取れなかった（他プロセスが保持し続けている）",
        ))
    }

    fn load(&self) -> io::Result<Doc> {
        match harness_core::boundary::read_to_string(&self.doc_path()) {
            Determination::Known(Some(t)) => serde_json::from_str(&t).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("待ち行列 {} が壊れている: {e}", self.doc_path().display()),
                )
            }),
            Determination::Known(None) => Ok(Doc::default()),
            Determination::Undetermined(u) => Err(io::Error::other(format!(
                "待ち行列 {} を読めない: {u}",
                self.doc_path().display()
            ))),
        }
    }

    fn save(&self, doc: &Doc) -> io::Result<()> {
        let body = serde_json::to_string(doc).map_err(io::Error::other)?;
        let tmp = self.dir.join(format!("queue.tmp.{}", std::process::id()));
        let res = (|| {
            let mut f = File::create(&tmp)?;
            f.write_all(body.as_bytes())?;
            f.sync_all()?;
            fs::rename(&tmp, self.doc_path())
        })();
        if res.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        res
    }

    fn reclaim(&self, doc: &mut Doc, now: u64) {
        let ttl = self.ttl_secs;
        doc.tickets.retain(|t| {
            t.last_seen.saturating_add(ttl) > now && crate::ledger::owner_alive(t.owner_pid)
        });
    }

    fn with_doc<T>(&self, now: u64, f: impl FnOnce(&mut Doc) -> T) -> io::Result<T> {
        let _g = self.lock()?;
        let mut doc = self.load()?;
        self.reclaim(&mut doc, now);
        let out = f(&mut doc);
        self.save(&doc)?;
        Ok(out)
    }

    /// 末尾に並ぶ（既にいれば位置を保って `last_seen` を更新）。戻り値は 0 始まりの位置。
    ///
    /// # Errors
    /// 空 key、または列の IO 不能・破損・ロック取得不能。
    pub fn enqueue(&self, key: &str, owner_pid: u32, now: u64) -> io::Result<usize> {
        self.place(key, owner_pid, now, false)
    }

    /// 先頭に並ぶ（既にいれば先頭へ移す）。先頭で `remove` したあと、後続の判定で通れなかった
    /// セッションが順番を失わないための戻し口。戻り値は 0（先頭）。
    ///
    /// # Errors
    /// `enqueue` と同じ。
    pub fn enqueue_front(&self, key: &str, owner_pid: u32, now: u64) -> io::Result<usize> {
        self.place(key, owner_pid, now, true)
    }

    fn place(&self, key: &str, owner_pid: u32, now: u64, front: bool) -> io::Result<usize> {
        if key.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "queue key が空",
            ));
        }
        self.with_doc(now, |doc| {
            let existing = doc.tickets.iter().position(|t| t.key == key);
            let ticket = Ticket {
                key: key.to_string(),
                owner_pid,
                last_seen: now,
            };
            match (existing, front) {
                (Some(i), false) => {
                    doc.tickets[i] = ticket;
                    i
                }
                (Some(i), true) => {
                    doc.tickets.remove(i);
                    doc.tickets.insert(0, ticket);
                    0
                }
                (None, false) => {
                    doc.tickets.push(ticket);
                    doc.tickets.len() - 1
                }
                (None, true) => {
                    doc.tickets.insert(0, ticket);
                    0
                }
            }
        })
    }

    /// 回収後の列の中での `key` の番。
    ///
    /// # Errors
    /// 列の IO 不能・破損・ロック取得不能（空列扱いにしない）。
    pub fn turn(&self, key: &str, now: u64) -> io::Result<Turn> {
        self.with_doc(now, |doc| {
            if doc.tickets.is_empty() {
                return Turn::Empty;
            }
            match doc.tickets.iter().position(|t| t.key == key) {
                None => Turn::Absent,
                Some(0) => Turn::Head,
                Some(n) => Turn::Behind(n),
            }
        })
    }

    /// `key` の ticket を外す（無ければ何もしない）。回収は行わない（時刻を持たない）。
    ///
    /// # Errors
    /// 列の IO 不能・破損・ロック取得不能。
    pub fn remove(&self, key: &str) -> io::Result<()> {
        let _g = self.lock()?;
        let mut doc = self.load()?;
        doc.tickets.retain(|t| t.key != key);
        self.save(&doc)
    }
}
