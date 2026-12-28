#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! spec bg-env-s-99 R3 (docs consistency, CLAUDE.md section 4): the prose that explains
//! `env -S` must match behaviour, which is Deny in main and subagent for any `$` or
//! backtick in the operand (R1; measured by env_split_dollar_backtick_99_20261228.rs).
//! The prose is read as text from `docs/specs/blastguard.md` and `src/detect/executors.rs`.
//!
//! DOES NOT PROVE: that the prose is otherwise accurate (only the R1 claims are checked);
//! the doc-comment extraction is a textual heuristic (contiguous `///` block above the fn).

use std::path::PathBuf;

fn crate_file(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// The contiguous `///` block directly above `fn <name>(`.
fn doc_block(src: &str, name: &str) -> String {
    let lines: Vec<&str> = src.lines().collect();
    let sig = format!("fn {name}(");
    let at = lines
        .iter()
        .position(|l| l.contains(&sig) && !l.trim_start().starts_with("//"))
        .unwrap_or_else(|| panic!("fn {name} not found"));
    let mut start = at;
    while start > 0 && lines[start - 1].trim_start().starts_with("///") {
        start -= 1;
    }
    // Skip attributes between the doc block and the fn (none expected, tolerated).
    assert!(start < at, "fn {name} has no doc comment");
    lines[start..at].join("\n")
}

#[test]
fn spec_doc_env_s_section_says_dollar_and_backtick_are_deny() {
    let md = crate_file("../../docs/specs/blastguard.md");
    let at = md
        .find("`env -S`／`--split-string` の operand")
        .expect("the env -S section is missing from docs/specs/blastguard.md");
    let end = md[at..].find("\n- **").map_or(md.len(), |n| at + n);
    let section = &md[at..end];
    assert!(
        section.contains("バッククォート") || section.contains("backtick"),
        "env -S section does not mention the backtick:\n{section}"
    );
    assert!(
        section.contains("Deny"),
        "env -S section does not say Deny:\n{section}"
    );
    assert!(
        !section.contains("Ask"),
        "env -S section still says Ask for forms that are Deny (main and subagent):\n{section}"
    );
}

#[test]
fn executors_doc_comments_do_not_call_the_dollar_form_ask() {
    let src = crate_file("src/detect/executors.rs");
    for name in ["env_split_argv", "env_split_string_verdict"] {
        let doc = doc_block(&src, name);
        assert!(
            !doc.contains("Ask"),
            "doc comment of {name} still says Ask for the `$`/backtick form (R1: Deny):\n{doc}"
        );
        assert!(
            doc.contains("Deny"),
            "doc comment of {name} does not say Deny:\n{doc}"
        );
    }
}
