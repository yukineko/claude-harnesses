// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Stage 4 piece 11 (docs/DESIGN-fde-stage4-sources.md): regression pin of the
//! scout skill's filing command. Expected to be GREEN already (it fixes existing
//! behaviour): every `backlog add` command line in
//! `crates/scout/skills/scout/SKILL.md` keeps `--tag scout` and `--repro-test`,
//! and never attaches a `hyp:` tag (only the hypothesis flow attaches `hyp:<id>`).
//!
//! scout is a skill-only plugin (no crate, no tests dir), so the pin lives in the
//! fde test suite, which consumes scout-filed tasks via `fde intake`.
//!
//! NOT proven here: the quality of what scout files, or that an LLM following the
//! skill really emits this command (this reads the instruction text, not a run).

use std::fs;
use std::path::PathBuf;

fn skill_text() -> String {
    let p: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "scout",
        "skills",
        "scout",
        "SKILL.md",
    ]
    .iter()
    .collect();
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// Every command that starts with `backlog add` at the beginning of a line
/// (after indentation), joined with its backslash-continued lines.
fn backlog_add_commands(text: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut cmds = vec![];
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_start().starts_with("backlog add --") {
            let mut cmd = String::new();
            loop {
                let l = lines[i].trim_end();
                let cont = l.ends_with('\\');
                cmd.push_str(l.trim_end_matches('\\'));
                cmd.push(' ');
                i += 1;
                if !cont || i >= lines.len() {
                    break;
                }
            }
            cmds.push(cmd);
        } else {
            i += 1;
        }
    }
    cmds
}

#[test]
fn scout_files_with_scout_tag_and_repro_test() {
    let cmds = backlog_add_commands(&skill_text());
    assert!(
        !cmds.is_empty(),
        "no `backlog add` command line found in the scout skill; the pin would be vacuous"
    );
    for c in &cmds {
        assert!(c.contains("--tag scout"), "`--tag scout` missing: {c}");
        assert!(c.contains("--repro-test"), "`--repro-test` missing: {c}");
    }
}

#[test]
fn scout_never_attaches_a_hypothesis_tag() {
    let text = skill_text();
    for c in backlog_add_commands(&text) {
        assert!(
            !c.contains("hyp:"),
            "scout must not file with a `hyp:` tag: {c}"
        );
    }
    assert!(
        !text.contains("--tag hyp"),
        "no `--tag hyp...` anywhere in the scout skill"
    );
}
