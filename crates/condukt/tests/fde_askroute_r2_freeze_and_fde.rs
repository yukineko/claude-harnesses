// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! fde askroute R2 (RED): the frozen table of fixed `--reversible <level>`
//! prose, plus "fde does not depend on riskgrade / delegate.rs is unchanged".
//!
//! Scope of the grep (spec): `crates/*/skills/**/SKILL.md` and
//! `crates/condukt/tests/backlog_f8240219.rs` only.
//!
//! A "fixed" mention is `--reversible` immediately followed by a literal level
//! word (`high|medium|low|true|false`); placeholders (`<low|medium|high>`,
//! `"$REV"`) are not fixed and are ignored.
//!
//! Table semantics: `Migrated` = this site must no longer carry a fixed
//! `--reversible <level>` (it was replaced by `condukt policy agree`);
//! `Intentional` = still fixed on purpose, with a per-row reason. A live fixed
//! mention not in the table as Intentional fails the test.
//!
//! Limits: rows are keyed by (path, line) as the spec lists them, so an edit
//! that shifts a listed line makes the test fail until the table is updated;
//! that is the intended "re-audit" trip-wire, not an accident.

use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, PartialEq, Eq)]
enum State {
    Migrated,
    Intentional,
}

struct Row {
    path: &'static str,
    line: usize,
    state: State,
    reason: &'static str,
}

const FROZEN: &[Row] = &[
    Row {
        path: "crates/condukt/skills/condukt/SKILL.md",
        line: 434,
        state: State::Migrated,
        reason: "Phase 3 agreement moves to `condukt policy agree` (A5 ruling + R3); the fixed claim must disappear",
    },
    Row {
        path: "crates/flow/skills/flow/SKILL.md",
        line: 176,
        state: State::Intentional,
        reason: "Step 0.5 policy-answer routing for an explicit exclusive lock: the --approval framing is deliberately fixed",
    },
    Row {
        path: "crates/flow/skills/flow/SKILL.md",
        line: 304,
        state: State::Intentional,
        reason: "Step 0.5 divert (--resolve): fixed on purpose so the answer routes through the approval framing",
    },
    Row {
        path: "crates/flow/skills/flow/SKILL.md",
        line: 406,
        state: State::Intentional,
        reason: "Step 0.5 policy-answer routing: --approval framing is intentionally pinned",
    },
    Row {
        path: "crates/flow/skills/flow/SKILL.md",
        line: 586,
        state: State::Intentional,
        reason: "Step 0.5 divert (--resolve): fixed on purpose, same routing as the other Step 0.5 sites",
    },
    Row {
        path: "crates/condukt/tests/backlog_f8240219.rs",
        line: 4,
        state: State::Intentional,
        reason: "doc comment quoting a past ticket's command; explanatory text, not an instruction",
    },
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/condukt has a repo root two levels up")
        .to_path_buf()
}

fn collect_skill_md(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_skill_md(&p, out);
        } else if p.file_name().is_some_and(|n| n == "SKILL.md") {
            out.push(p);
        }
    }
}

fn scan_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let crates = std::fs::read_dir(root.join("crates")).expect("crates/ must be readable");
    for c in crates.flatten() {
        collect_skill_md(&c.path().join("skills"), &mut files);
    }
    files.push(root.join("crates/condukt/tests/backlog_f8240219.rs"));
    files.sort();
    files
}

/// True when `line` contains `--reversible` followed by a literal level word.
fn has_fixed_reversible(line: &str) -> bool {
    let mut rest = line;
    while let Some(i) = rest.find("--reversible") {
        let after = rest[i + "--reversible".len()..].trim_start_matches([' ', '\t']);
        let word: String = after
            .chars()
            .take_while(|c| c.is_ascii_alphabetic())
            .collect();
        if matches!(word.as_str(), "high" | "medium" | "low" | "true" | "false") {
            return true;
        }
        rest = &rest[i + "--reversible".len()..];
    }
    false
}

/// Live fixed mentions as (repo-relative path, 1-based line).
fn live_fixed(root: &Path) -> Vec<(String, usize)> {
    let mut live = Vec::new();
    for f in scan_files(root) {
        let text = std::fs::read_to_string(&f)
            .unwrap_or_else(|e| panic!("cannot read {} (undetermined scan): {e}", f.display()));
        let rel = f
            .strip_prefix(root)
            .expect("under root")
            .to_string_lossy()
            .to_string();
        for (i, l) in text.lines().enumerate() {
            if has_fixed_reversible(l) {
                live.push((rel.clone(), i + 1));
            }
        }
    }
    live
}

#[test]
fn scanner_sees_the_known_fixed_mentions_and_ignores_placeholders() {
    // Control for the scanner (passes today): without this a scanner that finds
    // nothing would make every freeze assertion vacuous.
    assert!(has_fixed_reversible(
        "policy answer --risk low --reversible high --confidence high"
    ));
    assert!(has_fixed_reversible("--reversible   low"));
    assert!(!has_fixed_reversible("--reversible <low|medium|high>"));
    assert!(!has_fixed_reversible("--reversible \"$REV\""));
    let live = live_fixed(&repo_root());
    assert!(
        live.len() >= 5,
        "scanner must find the existing fixed mentions, found {live:?}"
    );
}

#[test]
fn table_rows_are_well_formed() {
    for r in FROZEN {
        if r.state == State::Intentional {
            assert!(
                !r.reason.trim().is_empty(),
                "intentional row {}:{} needs a reason",
                r.path,
                r.line
            );
        }
    }
    let condukt = FROZEN
        .iter()
        .find(|r| r.path == "crates/condukt/skills/condukt/SKILL.md" && r.line == 434)
        .expect("table must list condukt SKILL :434");
    assert_eq!(
        condukt.state,
        State::Migrated,
        "condukt SKILL Phase 3 (:434) must be migrated, not intentional (A5, R3)"
    );
}

#[test]
fn migrated_sites_no_longer_carry_a_fixed_reversible() {
    let root = repo_root();
    let live = live_fixed(&root);
    for r in FROZEN.iter().filter(|r| r.state == State::Migrated) {
        let still: Vec<_> = live.iter().filter(|(p, _)| p == r.path).collect();
        assert!(
            still.is_empty(),
            "{} is Migrated but still has fixed `--reversible <level>` at {still:?}",
            r.path
        );
    }
}

#[test]
fn every_live_fixed_mention_is_an_intentional_row() {
    let live = live_fixed(&repo_root());
    for (p, l) in &live {
        let ok = FROZEN
            .iter()
            .any(|r| r.state == State::Intentional && r.path == p && r.line == *l);
        assert!(
            ok,
            "unlisted (or migrated-but-still-present) fixed `--reversible <level>` at {p}:{l}; \
             add an Intentional row with a reason or migrate it"
        );
    }
}

#[test]
fn every_intentional_row_is_still_live() {
    // A row for a mention that no longer exists is stale and hides drift.
    let live = live_fixed(&repo_root());
    for r in FROZEN.iter().filter(|r| r.state == State::Intentional) {
        assert!(
            live.iter().any(|(p, l)| p == r.path && *l == r.line),
            "intentional row {}:{} has no live fixed mention (stale row)",
            r.path,
            r.line
        );
    }
}

// --- R2 does not change fde -------------------------------------------------

/// Base revision the spec was grepped at (provenance_commit).
const BASE: &str = "7693851d3";

#[test]
fn fde_does_not_depend_on_riskgrade() {
    let text = std::fs::read_to_string(repo_root().join("crates/fde/Cargo.toml"))
        .expect("crates/fde/Cargo.toml must be readable");
    assert!(
        !text.contains("riskgrade"),
        "fde must stay independent of riskgrade (A4)"
    );
}

#[test]
fn fde_delegate_rs_and_cargo_toml_are_unchanged_from_base() {
    // `git diff --exit-code <base> -- <paths>` compares the working tree to
    // BASE: 0 = unchanged, 1 = changed. Anything else (git missing, unknown
    // rev) is undetermined and fails.
    let mut cmd = Command::new("git");
    harness_core::git_env::scrub(&mut cmd);
    let out = cmd
        .current_dir(repo_root())
        .args([
            "diff",
            "--exit-code",
            "--quiet",
            BASE,
            "--",
            "crates/fde/src/delegate.rs",
            "crates/fde/Cargo.toml",
        ])
        .output()
        .expect("git must run");
    assert_eq!(
        out.status.code(),
        Some(0),
        "fde delegate.rs / Cargo.toml must be unchanged vs {BASE} (exit 1 = changed; other = undetermined): {}",
        String::from_utf8_lossy(&out.stderr)
    );
}
