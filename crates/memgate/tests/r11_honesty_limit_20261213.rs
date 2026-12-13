//! R11 (honesty limit) as a test, per user ruling 2026-12-13: the limits that
//! memgate states about itself must be present in README.ja.md, the main.rs
//! crate docstring, and (behaviourally, from the real binary) at the tail of
//! both the deny and the ask message. Every required phrase is derived from the
//! R11 statement in specs/harness-memgate.toml, not invented.
//!
//! The slug limit (user ruling 2026-12-13 「含める」): existence is checked only
//! when the R4 slug condition holds; otherwise the verdict is `ask`, not a pass.
//! It is part of "この限界" and must appear in the deny AND ask tails.
//!
//! There is deliberately no environment-variable seam to point the checkers at
//! other text: the mutation check is in-process (`checker_rejects_*`).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(rel: &str) -> String {
    let p = crate_dir().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// The leading `//!` block of main.rs, prefix stripped, lines joined by a space.
fn docstring() -> String {
    let src = read("src/main.rs");
    let mut out = String::new();
    for line in src.lines() {
        match line.strip_prefix("//!") {
            Some(rest) => {
                out.push_str(rest.trim());
                out.push(' ');
            }
            None => break,
        }
    }
    assert!(!out.trim().is_empty(), "main.rs has no leading //! docstring");
    out
}

/// Whitespace-insensitive so that line wrapping cannot hide or fake a phrase.
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<String>()
}

/// Needles missing from `text` (empty = all present).
fn missing<'a>(text: &str, needles: &[&'a str]) -> Vec<&'a str> {
    let h = squash(text);
    needles
        .iter()
        .copied()
        .filter(|n| !h.contains(&squash(n)))
        .collect()
}

fn require(label: &str, text: &str, needles: &[&str]) {
    let m = missing(text, needles);
    assert!(m.is_empty(), "{label} lacks the R11 statement(s): {m:?}");
}

const README_NEEDLES: &[&str] = &[
    // existence at write time only
    "宣言した対象が書き込み時点で実在する",
    // enforcement correctness is not proven
    "その mechanism が実際に規則を強制している・正しく動いていることは証明しない",
    // TOCTOU
    "TOCTOU",
    "後で対象が消えても 再検査しない",
    // #fragment: heading existence not checked
    "見出しの 実在は検査しない",
    // slug limit: existence checked only on slug match, otherwise ask (not a pass)
    "slug",
    "ask`（通過ではない）",
    // the false sentence must not be asserted
    "「memgate が入ったので memory の規則はすべて強制されている」とは言えない",
    // Bash writes are not seen (delegated to blastguard)
    "Bash は見ない",
    "blastguard",
];

const DOC_NEEDLES: &[&str] = &[
    "HONESTY LIMIT",
    "EXIST at write time",
    "does NOT prove that the cited mechanism actually enforces the rule or works",
    "not repeated",
    "TOCTOU",
    "`#fragment` is stripped and the heading's existence is not checked",
    // slug limit, slug-specific (not just the generic ask wording)
    "slug",
    "never an allow",
    "is a false sentence",
];

/// Phrases the honesty note at the tail of a deny / ask message must carry.
const TAIL_NEEDLES: &[&str] = &[
    "実在する」ことだけ",
    "実際に規則を強制していること",
    "再検査しません",
    "見出しの実在は検査していません",
    // slug -> ask clause (user ruling 2026-12-13 「含める」)
    "slug",
    "ask",
];

#[test]
fn readme_states_every_r11_limit() {
    require("README.ja.md", &read("README.ja.md"), README_NEEDLES);
}

#[test]
fn main_docstring_states_every_r11_limit() {
    require("main.rs //! docstring", &docstring(), DOC_NEEDLES);
}

/// In-process mutation check: removing any single needle from the REAL text
/// must make the checker report it missing. Proves the checker is not vacuous.
fn assert_checker_rejects_each_removal(label: &str, text: &str, needles: &[&str]) {
    assert!(
        missing(text, needles).is_empty(),
        "{label}: precondition: real text must satisfy the needles first"
    );
    let squashed = squash(text);
    for n in needles {
        let sn = squash(n);
        assert!(squashed.contains(&sn), "{label}: needle {n:?} not present");
        // Remove every occurrence so a duplicate elsewhere cannot mask it.
        let mutated = squashed.replace(&sn, "");
        let m = missing(&mutated, needles);
        assert!(
            m.contains(n),
            "{label}: checker did not notice removal of {n:?} (reported {m:?})"
        );
        let caught = std::panic::catch_unwind(|| require(label, &mutated, needles));
        assert!(caught.is_err(), "{label}: require() passed without {n:?}");
    }
}

#[test]
fn checker_rejects_removal_of_each_readme_needle() {
    assert_checker_rejects_each_removal("README.ja.md", &read("README.ja.md"), README_NEEDLES);
}

#[test]
fn checker_rejects_removal_of_each_docstring_needle() {
    assert_checker_rejects_each_removal("main.rs docstring", &docstring(), DOC_NEEDLES);
}

fn run_gate(home: &std::path::Path, payload: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_memgate"))
        .arg("gate")
        .env_clear()
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn memgate");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload.as_bytes())
        .expect("write payload");
    let out = child.wait_with_output().expect("wait memgate");
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

const NOTE_MARKER: &str = "注: memgate が確かめる";

/// Parse the gate output, assert the decision, and check the honesty note that
/// must be the TAIL of the reason (it starts at NOTE_MARKER and runs to the end).
fn assert_tail(out: &str, decision: &str) {
    let v: serde_json::Value = serde_json::from_str(out.lines().next().unwrap_or(""))
        .unwrap_or_else(|e| panic!("gate output is not JSON ({e}): {out}"));
    assert_eq!(
        v["hookSpecificOutput"]["permissionDecision"], decision,
        "{out}"
    );
    let reason = v["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecisionReason in: {out}"));
    let idx = reason
        .rfind(NOTE_MARKER)
        .unwrap_or_else(|| panic!("{decision} message has no honesty note: {reason}"));
    let tail = &reason[idx..];
    require(
        &format!("{decision} message tail"),
        tail,
        TAIL_NEEDLES,
    );
}

fn temp_home(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("memgate-r11-{tag}-{}", std::process::id()))
}

/// "deny message tail": a NotebookEdit into a memory dir is always denied.
#[test]
fn deny_message_ends_with_honesty_note() {
    let home = temp_home("deny");
    let mem = home.join(".claude/projects/-x-y/memory");
    std::fs::create_dir_all(&mem).expect("mkdir memory dir");
    let payload = serde_json::json!({
        "tool_name": "NotebookEdit",
        "cwd": "/",
        "tool_input": { "notebook_path": format!("{}/a.ipynb", mem.display()) },
    })
    .to_string();
    let out = run_gate(&home, &payload);
    let _ = std::fs::remove_dir_all(&home);
    assert_tail(&out, "deny");
}

/// "ask message tail": a well-formed `doc` declaration whose existence cannot be
/// confirmed (cwd is not a git repo, so the slug condition cannot hold; R4) is an
/// `ask`, never an allow.
#[test]
fn ask_message_ends_with_honesty_note() {
    let home = temp_home("ask");
    let mem = home.join(".claude/projects/-x-y/memory");
    let cwd = home.join("not-a-repo");
    std::fs::create_dir_all(&mem).expect("mkdir memory dir");
    std::fs::create_dir_all(&cwd).expect("mkdir cwd");
    let payload = serde_json::json!({
        "tool_name": "Write",
        "cwd": cwd.display().to_string(),
        "tool_input": {
            "file_path": format!("{}/rule.md", mem.display()),
            "content": "---\nname: rule\ndescription: r11 ask fixture\nmetadata:\n  enforced_by: doc docs/does-not-matter.md\n---\nbody\n",
        },
    })
    .to_string();
    let out = run_gate(&home, &payload);
    let _ = std::fs::remove_dir_all(&home);
    assert_tail(&out, "ask");
}
