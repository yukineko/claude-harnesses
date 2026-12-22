//! `fde pending add|list|resolve` and the P-pending predicate of
//! `fde stop-gate` (spec autonomy-enforce-1 R5).
//!
//! `<state dir>/pending.json` holds the items of all sessions, updated under the
//! exclusive lock `pending.lock`. `<state dir>/pending-stop/<sha256(session)>.json`
//! holds the hashes of the unresolved lists this session was already blocked on:
//! one list blocks a session once, whatever `stop_hook_active` says.
//!
//! Command exit codes: 0 done, 1 refused, 2 undetermined.

use std::path::{Path, PathBuf};

use harness_core::verdict::Determination;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::state::{self, LOCK_BOUND};
use crate::stop_gate::Outcome;
use crate::target;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    id: String,
    question: String,
    need: String,
    options: Vec<String>,
    answer: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Store {
    items: Vec<Item>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    blocked: Vec<String>,
}

fn data_path(state_dir: &Path) -> PathBuf {
    state_dir.join("pending.json")
}

fn lock_path(state_dir: &Path) -> PathBuf {
    state_dir.join("pending.lock")
}

fn hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn load(state_dir: &Path) -> Determination<Store> {
    match state::read_json::<Store>(&data_path(state_dir)) {
        Determination::Known(s) => Determination::known(s.unwrap_or_default()),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

/// Run `f` on the state dir, mapping "cannot determine" to exit 2.
fn with_state(f: impl FnOnce(&Path) -> Determination<i32>) -> i32 {
    let done = match target::state_dir() {
        Determination::Known(dir) => state::locked_update(&lock_path(&dir), LOCK_BOUND, || f(&dir)),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    };
    match done {
        Determination::Known(code) => code,
        Determination::Undetermined(why) => {
            eprintln!("fde pending: undetermined: {}", why.as_str());
            2
        }
    }
}

fn refused(msg: &str) -> i32 {
    eprintln!("fde pending: refused: {msg}");
    1
}

/// Write `store` and, when that succeeded, print `line`.
fn save(state_dir: &Path, store: &Store, line: &str) -> Determination<i32> {
    match state::write_json_atomic(&data_path(state_dir), store) {
        Determination::Known(()) => {
            println!("{line}");
            Determination::known(0)
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    }
}

pub fn add(question: &str, need: Option<&str>, options: Vec<String>) -> i32 {
    let need = need.unwrap_or("");
    if question.trim().is_empty() {
        return refused("--question must not be empty");
    }
    if need.trim().is_empty() {
        return refused("--need is required: say what you need from the human to proceed");
    }
    with_state(|dir| {
        let mut store = match load(dir) {
            Determination::Known(s) => s,
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        };
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let digest = hex(format!("{nanos}\n{}\n{question}\n{need}", store.items.len()).as_bytes());
        let id = format!("p-{}", digest.chars().take(8).collect::<String>());
        store.items.push(Item {
            id: id.clone(),
            question: question.to_string(),
            need: need.to_string(),
            options,
            answer: None,
        });
        save(dir, &store, &id)
    })
}

fn describe(item: &Item) -> String {
    let mut s = format!(
        "{} question: {}\n  need: {}",
        item.id, item.question, item.need
    );
    if !item.options.is_empty() {
        s.push_str(&format!("\n  options: {}", item.options.join(" | ")));
    }
    s
}

pub fn list() -> i32 {
    with_state(|dir| match load(dir) {
        Determination::Known(store) => {
            for item in store.items.iter().filter(|i| i.answer.is_none()) {
                println!("{}", describe(item));
            }
            Determination::known(0)
        }
        Determination::Undetermined(why) => Determination::Undetermined(why),
    })
}

pub fn resolve(id: &str, answer: &str) -> i32 {
    if answer.trim().is_empty() {
        return refused("--answer must not be empty");
    }
    with_state(|dir| {
        let mut store = match load(dir) {
            Determination::Known(s) => s,
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        };
        match store
            .items
            .iter_mut()
            .find(|i| i.id == id && i.answer.is_none())
        {
            Some(item) => item.answer = Some(answer.to_string()),
            None => return Determination::known(refused(&format!("no unresolved item {id}"))),
        }
        save(dir, &store, &format!("resolved {id}"))
    })
}

/// The block reason when `session` has not yet been blocked on the current
/// unresolved list; the hash is recorded before the reason is returned.
fn block_reason(state_dir: &Path, session: &str) -> Determination<Option<String>> {
    let store = match load(state_dir) {
        Determination::Known(s) => s,
        Determination::Undetermined(why) => return Determination::Undetermined(why),
    };
    let open: Vec<&Item> = store.items.iter().filter(|i| i.answer.is_none()).collect();
    if open.is_empty() {
        return Determination::known(None);
    }
    let listed: Vec<String> = open.iter().map(|i| describe(i)).collect();
    let list = listed.join("\n");
    let hash = hex(list.as_bytes());
    let marker_path = state_dir
        .join("pending-stop")
        .join(format!("{}.json", hex(session.as_bytes())));
    state::locked_update(&lock_path(state_dir), LOCK_BOUND, || {
        let mut marker = match state::read_json::<Marker>(&marker_path) {
            Determination::Known(m) => m.unwrap_or_default(),
            Determination::Undetermined(why) => return Determination::Undetermined(why),
        };
        if marker.blocked.contains(&hash) {
            return Determination::known(None);
        }
        marker.blocked.push(hash.clone());
        match state::write_json_atomic(&marker_path, &marker) {
            Determination::Known(()) => Determination::known(Some(format!(
                "fde stop-gate: 未解決の pending が {} 件あります。まとめて AskUserQuestion で聞け（4 問ずつ）。\
                 回答は `fde pending resolve <id> --answer <A>` で記録する。\n{list}",
                open.len()
            ))),
            Determination::Undetermined(why) => Determination::Undetermined(why),
        }
    })
}

/// P-pending, the lowest-priority predicate. It only turns an allow into a
/// block, and only with no background task and no explicit user stop; a block
/// or an undetermined outcome is returned unchanged. An unreadable or
/// unwritable pending / marker file never blocks: it is said in a
/// `systemMessage`.
pub fn apply_to_stop(
    outcome: Outcome,
    session: Option<&str>,
    background: usize,
    user_stop: bool,
) -> Outcome {
    let allows = matches!(
        outcome,
        Outcome::Allow | Outcome::Notice(_) | Outcome::Advisory(_)
    );
    let Some(session) = session.filter(|s| !s.trim().is_empty()) else {
        return outcome;
    };
    if !allows || background > 0 || user_stop {
        return outcome;
    }
    let judged = match target::state_dir() {
        Determination::Known(dir) => block_reason(&dir, session),
        Determination::Undetermined(why) => Determination::Undetermined(why),
    };
    match judged {
        Determination::Known(None) => outcome,
        Determination::Known(Some(reason)) => Outcome::Block(match outcome {
            Outcome::Notice(n) | Outcome::Advisory(n) => format!("{n}\n{reason}"),
            _ => reason,
        }),
        Determination::Undetermined(why) => {
            let msg = format!(
                "fde stop-gate: pending の確認ができないので、pending ではブロックしません: {}。\
                 必要なもの: このファイルを読み書きできる正しい JSON に直す（直せなければ退避する）。\
                 直したら `fde pending list` で確認し、失われた項目は `fde pending add` で積み直す。",
                why.as_str()
            );
            match outcome {
                Outcome::Notice(n) => Outcome::Notice(format!("{n}\n{msg}")),
                Outcome::Advisory(n) => Outcome::Advisory(format!("{n}\n{msg}")),
                _ => Outcome::Notice(msg),
            }
        }
    }
}
