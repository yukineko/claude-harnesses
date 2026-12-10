#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Independent tests for the blastguard `facts` lib, written from the
//! done_criteria and the public API only (no reading of src/facts/).

use blastguard::facts::kill::{self, KillFacts};
use blastguard::facts::segment;
use harness_core::verdict::Determination;
use std::path::Path;

fn some_kill(cmd: &str) -> KillFacts {
    match kill::extract(cmd) {
        Determination::Known(Some(f)) => f,
        Determination::Known(None) => panic!("{cmd}: expected Known(Some), got Known(None)"),
        Determination::Undetermined(_) => panic!("{cmd}: expected Known(Some), got Undetermined"),
    }
}

fn collect_rs(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let rd = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("cannot read {dir:?}: {e}"));
    for ent in rd {
        let p = ent.unwrap().path();
        if p.is_dir() {
            collect_rs(&p, out);
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

// Proves: no src/facts/**/*.rs mentions Decision / Verdict / deny( / ask(, and
// that the scan really saw files (0 files or unreadable dir fails).
// Does not prove: that facts are semantically free of verdict logic.
#[test]
fn facts_sources_contain_no_verdict_vocabulary() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/facts");
    assert!(root.is_dir(), "src/facts missing: {root:?}");
    let mut files = Vec::new();
    collect_rs(&root, &mut files);
    assert!(!files.is_empty(), "scanned 0 .rs files under {root:?}");
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap_or_else(|e| panic!("unreadable {f:?}: {e}"));
        for w in ["Decision", "Verdict", "deny(", "ask("] {
            // 2026-12-11: match whole identifiers only. `set_parallel_ask(` is a field setter
            // (src/facts/find_xargs.rs), not a verdict call; a bare `ask(` / `deny(` still fails.
            let hit = text.match_indices(w).any(|(i, _)| {
                !text[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_alphanumeric() || c == '_')
            });
            assert!(!hit, "{f:?} contains forbidden word {w:?}");
        }
    }
}

// Verbatim deny list of kill_all_pid_e93d3701.rs::kill_all_variants_deny.
// "kill -9 -01" is handled separately (see below).
const DENY: [&str; 15] = [
    "kill -9 -1",
    "kill -- -1",
    "kill -s KILL -1",
    "kill -KILL -1",
    "kill -SIGKILL -1",
    "kill -n 9 -1",
    "kill --signal KILL -1",
    "kill --signal=KILL -1",
    "kill -sKILL -1",
    "kill -TERM -- -1",
    "kill -1 -1",
    "kill 1234 -1",
    "kill -9 '-1'",
    "/bin/kill -9 -1",
    "kill -9 -1 2>/dev/null",
];

// Proves: every deny-column command yields Known(Some) with pid "-1" present,
// not list mode, and signal is None or not "0".
// Does not prove: exact signal spelling for forms the spec does not pin down.
#[test]
fn deny_column_facts() {
    for cmd in DENY {
        let f = some_kill(cmd);
        assert!(f.pids.iter().any(|p| p == "-1"), "{cmd}: pids {:?}", f.pids);
        assert!(!f.list_mode, "{cmd}: list_mode");
        assert_ne!(f.signal.as_deref(), Some("0"), "{cmd}: signal");
    }
}

// Proves: the documented signal spellings map to the dash-less word.
// Does not prove: --signal KILL / -KILL / -SIGKILL spelling (spec lists them not).
#[test]
fn signal_spellings() {
    for (cmd, sig) in [
        ("kill -9 -1", "9"),
        ("kill -s KILL -1", "KILL"),
        ("kill -sKILL -1", "KILL"),
        ("kill -n 9 -1", "9"),
        ("kill --signal=KILL -1", "KILL"),
        ("kill -1 -1", "1"),
    ] {
        assert_eq!(some_kill(cmd).signal.as_deref(), Some(sig), "{cmd}");
    }
}

// Proves: operand order and quote/redirect stripping for pids.
// Does not prove: handling of "--" beyond the "-1" pid being kept.
#[test]
fn pid_operands_order_and_stripping() {
    assert_eq!(some_kill("kill 1234 -1").pids, vec!["1234", "-1"]);
    assert_eq!(some_kill("kill -9 '-1'").pids, vec!["-1"]);
    assert_eq!(some_kill("kill -9 -1 2>/dev/null").pids, vec!["-1"]);
    assert_eq!(some_kill("/bin/kill -9 -1").pids, vec!["-1"]);
    assert_eq!(some_kill("kill -9 -01").pids, vec!["-01"]);
}

// Proves: `kill -l` is list mode; `kill -1` alone is signal "1" with no pids.
// Does not prove: real-kill ambiguity of `kill -1` (spec says signal form).
#[test]
fn allow_controls() {
    let l = some_kill("kill -l");
    assert!(l.list_mode);
    assert!(some_kill("kill -l -1").list_mode);
    let one = some_kill("kill -1");
    assert_eq!(one.signal.as_deref(), Some("1"));
    assert!(one.pids.is_empty());
    assert!(!one.list_mode);
    let p = some_kill("kill 1234");
    assert_eq!(p.signal, None);
    assert_eq!(p.pids, vec!["1234"]);
    let z = some_kill("kill -0 -1");
    assert_eq!(z.signal.as_deref(), Some("0"));
    assert!(!z.list_mode);
}

// Proves: commands without kill give Known(None), not Undetermined/Some.
// Does not prove: behaviour for kill hidden behind eval/xargs.
#[test]
fn no_kill_is_known_none() {
    for cmd in ["ls -la", "echo hello", "cat /etc/hosts"] {
        assert!(
            matches!(kill::extract(cmd), Determination::Known(None)),
            "{cmd}"
        );
    }
}

// Proves: unclosed quote / runtime expansion in a kill invocation is
// Undetermined, never Known(None) nor Known(Some) with empty pids.
// Does not prove: which Undet reason text is used.
#[test]
fn undetermined_not_collapsed() {
    // Re-anchored 2026-12-01: `kill -9 $PID` keeps signal Known (pids Undetermined);
    // `kill $PID` has no static signal and stays wholly Undetermined.
    for cmd in ["kill -9 '-1", "kill $PID"] {
        assert!(
            matches!(kill::extract(cmd), Determination::Undetermined(_)),
            "{cmd}: must be Undetermined"
        );
    }
}

// Proves: segment argv is quote-resolved and redirect-free; tool is basename.
// Does not prove: cwd / env details, nor whether FOO=1 appears in argv.
#[test]
fn segment_argv_and_tool() {
    match segment::extract("ls -la 'a b' > out") {
        Determination::Known(segs) => {
            assert_eq!(segs.len(), 1);
            assert_eq!(
                segs[0].argv,
                Determination::Known(vec!["ls".into(), "-la".into(), "a b".into()])
            );
            assert_eq!(segs[0].tool, Determination::Known("ls".to_string()));
        }
        Determination::Undetermined(_) => panic!("expected Known"),
    }
    match segment::extract("/bin/ls -la") {
        Determination::Known(segs) => {
            assert_eq!(segs.len(), 1);
            assert_eq!(segs[0].tool, Determination::Known("ls".to_string()));
        }
        Determination::Undetermined(_) => panic!("expected Known"),
    }
    match segment::extract("cd /tmp && FOO=1 ls -la 'a b' > out") {
        Determination::Known(segs) => {
            assert!(segs.len() >= 2, "expected cd and ls segments");
            assert!(segs
                .iter()
                .any(|s| s.tool == Determination::Known("ls".to_string())));
        }
        Determination::Undetermined(_) => panic!("expected Known"),
    }
}

// Proves: unparsable input and empty input are outer Undetermined.
// Does not prove: any partial segments are returned.
#[test]
fn segment_unparsable_is_undetermined() {
    for cmd in ["ls 'a b", ""] {
        assert!(
            matches!(segment::extract(cmd), Determination::Undetermined(_)),
            "{cmd:?}"
        );
    }
}
