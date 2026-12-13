//! NOTE (stage 3 piece 14): `/flow` is now a shim and the loop body moved to
//! `/fde:loop`. The prose tests that pinned the old loop body were removed
//! (superseded by `crates/fde/tests/stage3_p4_*`, `stage3_p13_loop_skill`,
//! `stage3_p14_loop_selfcontained`); only the plugin layout / version lockstep
//! test (`h_layout_and_version_lockstep`) and the helper self-test remain here.
//! The text below records the original rulings those tests were pinned to.
//!
//! Contract tests for the /flow skill prose (`skills/flow/SKILL.md`, the READMEs)
//! and the plugin layout, pinned to the user rulings of 2026-11-21 (verbatim):
//!
//! - 「flowは問題解決がおわるまで止まることがないようにすること。問題解決とは
//!   backlogなりissuesなりがなくなるまですすめること。」
//! - 「課題を指定されたときは、その課題が実現、解決されるところまですすむこと」
//! - Stop reasons kept: ONLY the circuit breaker (`condukt circuit check` trip).
//!   Removed: budget over/undetermined as an early exit, the compaction handoff,
//!   human-judgment waits.
//! - 「破壊はdeny,未測定はreject,autoで自答はいいが解決できないときは別の問いか
//!   cancel, 基本はすべてAllow」 — every /flow human gate goes through
//!   `condukt policy answer --resolve`, and `condukt circuit check` is called with
//!   `--no-compaction-axis`.
//!
//! Written by an independent test author (not the implementer), CLAUDE.md §2(a).
//!
//! # Robustness
//!
//! Command assertions are made on fenced code blocks (``` ... ```), with
//! backslash-continued lines joined and a trailing `  # comment` dropped, so a
//! command mentioned only in prose does not satisfy (or break) them. Prose
//! assertions use stable anchors: section headings (`### Step 0`, `### Step 0.5`,
//! `#### 3-1.`) and fixed phrases named by the spec.
//!
//! # What these tests do NOT prove
//!
//! They pin the text the LLM driver reads; they do not run /flow. That the
//! binaries behave as the prose says is covered elsewhere (`tests/stop_gate.rs`,
//! condukt's policy/circuit tests, `scripts/test_flow_snippets_{a,b}.py`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(p: &Path) -> String {
    fs::read_to_string(p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// A fenced block: info-string language, body lines, and the 0-based line
/// index of the opening fence in the source text.
struct Fence {
    #[allow(dead_code)]
    lang: String,
    body: Vec<String>,
    start_line: usize,
}

/// Every ``` fenced block in `text` (indentation before the fence tolerated).
/// An unterminated fence is a test failure, not silently ignored.
fn fences(text: &str) -> Vec<Fence> {
    let mut out = Vec::new();
    let mut cur: Option<Fence> = None;
    for (i, line) in text.lines().enumerate() {
        let t = line.trim_start();
        if let Some(rest) = t.strip_prefix("```") {
            match cur.take() {
                Some(f) => out.push(f),
                None => {
                    cur = Some(Fence {
                        lang: rest.trim().to_string(),
                        body: Vec::new(),
                        start_line: i,
                    })
                }
            }
            continue;
        }
        if let Some(f) = cur.as_mut() {
            f.body.push(line.to_string());
        }
    }
    assert!(cur.is_none(), "unterminated fenced block in text");
    out
}

/// Logical command lines of a fence: `\`-continued lines joined with a space,
/// a trailing `  # comment` (two+ spaces then `#`) dropped, whitespace trimmed.
fn logical_lines(f: &Fence) -> Vec<String> {
    let mut out = Vec::new();
    let mut acc = String::new();
    for raw in &f.body {
        let l = raw.trim();
        if let Some(head) = l.strip_suffix('\\') {
            acc.push_str(head.trim_end());
            acc.push(' ');
            continue;
        }
        acc.push_str(l);
        out.push(strip_comment(&acc).trim().to_string());
        acc.clear();
    }
    if !acc.is_empty() {
        out.push(strip_comment(&acc).trim().to_string());
    }
    out
}

/// Drop a trailing shell comment introduced by two-or-more spaces then `#`
/// (the SKILL's convention, e.g. `cmd   # note`). A line that IS a comment
/// becomes empty.
fn strip_comment(l: &str) -> String {
    if l.trim_start().starts_with('#') {
        return String::new();
    }
    let b = l.as_bytes();
    for i in 0..b.len() {
        if b[i] == b'#' && i >= 2 && b[i - 1] == b' ' && b[i - 2] == b' ' {
            return l[..i].to_string();
        }
    }
    l.to_string()
}

/// All logical command lines across every fence in `text` containing `needle`.
fn fenced_cmds(text: &str, needle: &str) -> Vec<String> {
    fences(text)
        .iter()
        .flat_map(logical_lines)
        .filter(|l| l.contains(needle))
        .collect()
}

/// Section from the heading line accepted by `is_start` up to (not including)
/// the next line starting with `stop_prefix`, or a heading of strictly higher
/// level than `level` (`#` count). Panics if the heading is absent.
fn section(text: &str, is_start: impl Fn(&str) -> bool, stop_prefix: &str, level: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|l| is_start(l)).unwrap_or_else(|| {
        panic!("SKILL.md has no section heading for stop_prefix {stop_prefix:?}")
    });
    let mut out = vec![lines[start]];
    for l in &lines[start + 1..] {
        if l.starts_with(stop_prefix) {
            break;
        }
        let hashes = l.chars().take_while(|c| *c == '#').count();
        if hashes > 0 && hashes < level && l[hashes..].starts_with(' ') {
            break;
        }
        out.push(l);
    }
    out.join("\n")
}

/// `### Step 0` (not `### Step 0.5`).
fn step0(text: &str) -> String {
    section(
        text,
        |l| {
            l.strip_prefix("### Step 0").is_some_and(|r| {
                !r.starts_with('.') && !r.starts_with(|c: char| c.is_ascii_digit())
            })
        },
        "### ",
        3,
    )
}

fn step0_5(text: &str) -> String {
    section(text, |l| l.starts_with("### Step 0.5"), "### ", 3)
}

/// `#### 3-1.` up to the next `#### ` (so `#### 3-1.5.` ends it).
fn step3_1(text: &str) -> String {
    section(text, |l| l.starts_with("#### 3-1."), "#### ", 4)
}

/// Backtick inline-code spans outside fenced blocks.
fn inline_spans(text: &str) -> Vec<String> {
    let fenced: std::collections::HashSet<usize> = fences(text)
        .iter()
        .flat_map(|f| f.start_line..=f.start_line + f.body.len() + 1)
        .collect();
    let mut out = Vec::new();
    for (i, l) in text.lines().enumerate() {
        if fenced.contains(&i) {
            continue;
        }
        let parts: Vec<&str> = l.split('`').collect();
        for (k, p) in parts.iter().enumerate() {
            if k % 2 == 1 && k + 1 < parts.len() {
                out.push((*p).to_string());
            }
        }
    }
    out
}

/// `key = "value"` inside the `[package]` table of a Cargo.toml.
fn package_field(toml: &str, key: &str) -> Option<String> {
    let mut in_pkg = false;
    for l in toml.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            in_pkg = t == "[package]";
            continue;
        }
        if !in_pkg {
            continue;
        }
        if let Some((k, v)) = t.split_once('=') {
            if k.trim() == key {
                return Some(v.trim().trim_matches('"').to_string());
            }
        }
    }
    None
}

#[test]
fn h_layout_and_version_lockstep() {
    let cargo = crate_dir().join("Cargo.toml");
    assert!(cargo.is_file(), "crates/flow/Cargo.toml missing");
    let toml = read(&cargo);
    assert_eq!(package_field(&toml, "name").as_deref(), Some("flow"));
    let cv = package_field(&toml, "version").expect("[package].version");

    let pj: serde_json::Value =
        serde_json::from_str(&read(&crate_dir().join(".claude-plugin/plugin.json"))).unwrap();
    assert_eq!(pj["name"], "flow");
    let pv = pj["version"]
        .as_str()
        .expect("plugin.json version")
        .to_string();

    let mp: serde_json::Value = serde_json::from_str(&read(
        &crate_dir().join("../../.claude-plugin/marketplace.json"),
    ))
    .unwrap();
    let entries: Vec<&serde_json::Value> = mp["plugins"]
        .as_array()
        .expect("marketplace plugins[]")
        .iter()
        .filter(|p| p["name"] == "flow")
        .collect();
    assert_eq!(
        entries.len(),
        1,
        "exactly one flow entry in marketplace.json"
    );
    let mv = entries[0]["version"]
        .as_str()
        .expect("marketplace flow version")
        .to_string();

    assert_eq!(
        (&pv, &mv),
        (&cv, &cv),
        "plugin.json / marketplace.json / Cargo.toml versions differ"
    );
}

// ------------------------------------------------- self-tests of the helpers

#[test]
fn helpers_join_continuations_and_strip_comments() {
    let t = "x\n```bash\nOUT=$(condukt policy answer \\\n   --risk low --resolve)   # c\n# only comment\n```\n";
    let cmds = fenced_cmds(t, "condukt policy answer");
    assert_eq!(
        cmds,
        vec!["OUT=$(condukt policy answer --risk low --resolve)".to_string()]
    );
    let t2 = "### Step 0 — a\nA\n### Step 0.5 — b\nB\n";
    assert_eq!(step0(t2), "### Step 0 — a\nA");
    assert_eq!(step0_5(t2), "### Step 0.5 — b\nB");
    let t3 = "#### 3-1. x\n1\n#### 3-1.5. y\n2\n";
    assert_eq!(step3_1(t3), "#### 3-1. x\n1");
    assert_eq!(
        inline_spans("a `b c` d\n```\n`e`\n```\n"),
        vec!["b c".to_string()]
    );
}
