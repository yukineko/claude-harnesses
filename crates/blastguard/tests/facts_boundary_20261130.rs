#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! facts lib の境界と kill facts の RED テスト (task facts-lib,
//! docs/specs/blastguard-declarative-rules.md §4 / §10)。
//!
//! # 実装者が満たす公開 API (このテストが固定する)
//!
//! `crates/blastguard/src/lib.rs` に `pub mod facts;` を追加し、
//! `src/facts/mod.rs` と `src/facts/kill.rs` を作る。
//!
//! ```ignore
//! // blastguard::facts::kill
//! #[derive(Debug, Clone, PartialEq, Eq)]
//! pub struct KillFacts {
//!     /// 指定シグナル。`-9`/`-s KILL`/`-sKILL`/`-n 9`/`--signal=KILL` を
//!     /// 先頭のダッシュ無しの語として保持する ("9", "KILL", "SIGKILL")。
//!     /// 未指定は `None`。`-0` は `Some("0")`。
//!     pub signal: Option<String>,
//!     /// `-l`/`-L`/`--list`/`--table`。true なら何も送信しない。
//!     pub list_mode: bool,
//!     /// PID オペランド列 (引用符・リダイレクト除去後の語、出現順)。
//!     /// option 文法で確定したものだけ。`kill -1` 単独は signal=1・pids=[]。
//!     pub pids: Vec<String>,
//! }
//!
//! pub fn extract(command: &str) -> harness_core::verdict::Determination<Option<KillFacts>>;
//! ```
//!
//! 三値の意味: `Known(None)` = kill コマンドではない (Absent)、
//! `Known(Some(f))` = 抽出できた、`Undetermined(_)` = kill だが facts を
//! 確定できない (例: pid が `$pid` のような実行時展開)。
//! 空 `pids` や既定値で Undetermined を代用してはならない。
//! option 文法は `src/detect/kill.rs` と同一 (最初の `-WORD` がシグナル、
//! signal 指定後の `-N` は pid、`--` 以降は全て pid)。
//! facts lib は判定を持たない: `Decision`/`Verdict`/`deny(`/`ask(` を含めない。

use blastguard::facts::kill::{extract, KillFacts};
use harness_core::verdict::Determination;
use std::path::{Path, PathBuf};

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
    for ent in rd {
        let p = ent.expect("dir entry").path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push(p);
        }
    }
}

#[test]
fn facts_lib_has_no_verdict_vocabulary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/facts");
    let mut files = Vec::new();
    if root.is_dir() {
        collect_rs(&root, &mut files);
    }
    assert!(
        !files.is_empty(),
        "no .rs files under {} (an empty scan must fail, spec §10)",
        root.display()
    );
    let mut hits = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        for needle in ["Decision", "Verdict", "deny(", "ask("] {
            if text.contains(needle) {
                hits.push(format!("{}: {needle}", f.display()));
            }
        }
    }
    assert!(hits.is_empty(), "facts lib must not judge: {hits:?}");
}

fn known(cmd: &str) -> KillFacts {
    match extract(cmd) {
        Determination::Known(Some(f)) => f,
        other => panic!("{cmd}: expected Known(Some(_)), got {other:?}"),
    }
}

#[test]
fn deny_column_has_pid_minus_one_signal_nonzero_not_list() {
    for cmd in [
        "kill -9 -1",
        "kill -- -1",
        "kill -sKILL -1",
        "/bin/kill -9 -1",
        "kill -9 '-1'",
        "kill -9 -1 2>/dev/null",
    ] {
        let f = known(cmd);
        assert!(f.pids.iter().any(|p| p == "-1"), "{cmd}: pids={:?}", f.pids);
        assert_ne!(f.signal.as_deref(), Some("0"), "{cmd}");
        assert!(!f.list_mode, "{cmd}");
    }
}

#[test]
fn signal_is_normalized_per_form() {
    assert_eq!(known("kill -9 -1").signal.as_deref(), Some("9"));
    assert_eq!(known("kill -sKILL -1").signal.as_deref(), Some("KILL"));
    assert_eq!(known("kill -- -1").signal, None);
}

#[test]
fn allow_controls() {
    let f = known("kill -l");
    assert!(f.list_mode);

    let f = known("kill -1");
    assert_eq!(f.signal.as_deref(), Some("1"));
    assert!(f.pids.is_empty());
    assert!(!f.list_mode);

    let f = known("kill -0 -1");
    assert_eq!(f.signal.as_deref(), Some("0"));
    assert_eq!(f.pids, vec!["-1".to_string()]);

    let f = known("kill 1234");
    assert_eq!(f.signal, None);
    assert_eq!(f.pids, vec!["1234".to_string()]);
    assert!(!f.list_mode);
}

#[test]
fn runtime_expansion_is_undetermined_not_empty() {
    // Re-anchored 2026-12-01 (ruling 「signal 0 だけ Allow」): with no static
    // signal the whole command is Undetermined; with a static signal the signal
    // stays Known and only `pids` is Undetermined (see next test).
    for cmd in ["kill $pid", "kill -0$x"] {
        assert!(
            matches!(extract(cmd), Determination::Undetermined(_)),
            "{cmd}: expected Undetermined, got {:?}",
            extract(cmd)
        );
    }
}

#[test]
fn runtime_pid_with_static_signal_keeps_signal_known() {
    // Re-anchored 2026-12-01 (user ruling: bash re-reads options after the signal, so an
    // unquoted general variable makes the signal undetermined; `$$ $! $PPID` and a
    // double-quoted `"$pid"` do not).
    for (cmd, sig) in [
        ("kill -9 \"$pid\"", Some("9")),
        ("kill -0 $$", Some("0")),
        ("kill -9 $pid", None),
    ] {
        match extract(cmd) {
            Determination::Known(Some(f)) => {
                assert_eq!(f.signal.as_deref(), sig, "{cmd}");
                assert_eq!(f.signal_undetermined.is_some(), sig.is_none(), "{cmd}");
                assert!(f.pids.is_empty(), "{cmd}: expanded word must not be a pid");
                assert!(f.pids_undetermined.is_some(), "{cmd}");
            }
            other => panic!("{cmd}: expected Known with undetermined pids, got {other:?}"),
        }
    }
}

#[test]
fn non_kill_command_is_absent() {
    assert!(matches!(extract("ls -la"), Determination::Known(None)));
}
