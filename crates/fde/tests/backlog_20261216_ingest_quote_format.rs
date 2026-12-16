// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! `fde ingest check` の引用行書式（質問行の直下かつ行頭）が `--help` と SKILL.md に明記されている。
//! Run: `cargo test -p fde --test backlog_20261216_ingest_quote_format -- --ignored`

use std::fs;
use std::path::PathBuf;
use std::process::Command;

#[test]
#[ignore = "RED(backlog:ingest-format): `fde ingest check --help` に引用行の書式(直下・行頭)が無い"]
fn ingest_check_help_states_quote_line_format() {
    let o = Command::new(env!("CARGO_BIN_EXE_fde"))
        .args(["ingest", "check", "--help"])
        .output()
        .expect("spawn fde");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    for w in ["直下", "行頭"] {
        assert!(
            text.contains(w),
            "`fde ingest check --help` に `{w}` が無い: {text}"
        );
    }
}

#[test]
#[ignore = "RED(backlog:ingest-format): SKILL.md の ingest check 説明に引用行の書式(直下・行頭)が無い"]
fn skill_md_ingest_check_paragraph_states_quote_line_format() {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("skills/fde/SKILL.md");
    let md = fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()));
    let lines: Vec<&str> = md.lines().collect();
    let idx = lines
        .iter()
        .position(|l| l.contains("ingest check"))
        .expect("SKILL.md に `ingest check` が無い");
    // 近傍: 該当行を含む段落（空行区切り）と、その前後 5 行。
    let lo = idx.saturating_sub(5);
    let hi = (idx + 6).min(lines.len());
    let mut s = idx;
    while s > 0 && !lines[s - 1].trim().is_empty() {
        s -= 1;
    }
    let mut e = idx;
    while e + 1 < lines.len() && !lines[e + 1].trim().is_empty() {
        e += 1;
    }
    let near = lines[lo.min(s)..hi.max(e + 1)].join("\n");
    for w in ["直下", "行頭"] {
        assert!(
            near.contains(w),
            "SKILL.md の `ingest check` 近傍に `{w}` が無い: {near}"
        );
    }
}
