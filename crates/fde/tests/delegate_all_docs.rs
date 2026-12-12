//! R11 (fde-delegate-all): docs agree with the delegated-push code. Text assertions only.
//! Test author != implementer. The base commit below is the ratified base; section 8 of
//! CLAUDE.md must stay byte-identical to it.

// Whole-file integration test: unwrap/expect/panic are intentional asserts here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;
use std::process::Command;

const BASE: &str = "c86cb9ac5c0cbf93dad4310070517121da51ea5f";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(rel: &str) -> String {
    let p = root().join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("cannot read {}: {e}", p.display()))
}

/// Text of "### <n>. ..." up to the next "### " or "## " heading.
fn section(doc: &str, n: u32) -> String {
    let marker = format!("### {n}. ");
    let start = doc
        .find(&marker)
        .unwrap_or_else(|| panic!("heading {marker} missing"));
    let rest = &doc[start + marker.len()..];
    let end = rest
        .find("\n### ")
        .into_iter()
        .chain(rest.find("\n## "))
        .min()
        .unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn claude_md_s2_push_bullet_is_post_hoc() {
    let s2 = section(&read("CLAUDE.md"), 2);
    let lines: Vec<&str> = s2.lines().collect();
    let i = lines
        .iter()
        .position(|l| l.contains("push"))
        .expect("section 2 must mention push");
    let mut a = i;
    while a > 0 && !lines[a].starts_with("- ") {
        a -= 1;
    }
    let mut b = i + 1;
    while b < lines.len() && !lines[b].trim().is_empty() && !lines[b].starts_with("- ") {
        b += 1;
    }
    let bullet = lines[a..b].join("\n");
    assert!(
        bullet.contains("事後"),
        "push bullet of CLAUDE.md section 2 must state post-hoc (事後) review:\n{bullet}"
    );
}

#[test]
fn claude_md_s2_human_ask_sentence_is_scoped_by_list() {
    let s2 = section(&read("CLAUDE.md"), 2);
    let sentence = "今までどおり**作業を止め、`AskUserQuestion` で人間に投げる**";
    let at = s2
        .find(sentence)
        .unwrap_or_else(|| panic!("sentence missing: {sentence}"));
    let tail: String = s2[at + sentence.len()..].chars().take(600).collect();
    for kw in ["delete", "production", "payment", "external send"] {
        assert!(
            tail.contains(kw),
            "list after the Ask sentence must contain `{kw}`; tail:\n{tail}"
        );
    }
    assert!(
        s2.contains("ratify = \"human\""),
        "section 2 must name `ratify = \"human\"` targets as a stopping point"
    );
}

#[test]
fn claude_md_s8_is_byte_identical_to_base() {
    let out = Command::new("git")
        .args(["show", &format!("{BASE}:CLAUDE.md")])
        .current_dir(root())
        .output()
        .expect("git show failed to start");
    assert!(
        out.status.success(),
        "cannot read base CLAUDE.md (undetermined): {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let base = String::from_utf8(out.stdout).expect("base CLAUDE.md utf8");
    assert_eq!(
        section(&base, 8),
        section(&read("CLAUDE.md"), 8),
        "CLAUDE.md section 8 must not change"
    );
}

#[test]
fn push_grant_md_describes_delegated_path() {
    let d = read("docs/specs/push-grant.md");
    for needle in [
        "fde push-grant --delegated",
        "push = \"human\"",
        "A20",
        "widen",
        "self-declared",
        "remotes =",
        "push.toml",
    ] {
        assert!(d.contains(needle), "push-grant.md must contain `{needle}`");
    }
    assert!(
        !d.contains("main の push は、60 minutes 以内の人間の回答を要する"),
        "the old 60-minute human-answer line must be replaced"
    );
}

#[test]
fn skill_and_readme_state_push_toml_and_self_declared() {
    for rel in ["crates/fde/skills/fde/SKILL.md", "crates/fde/README.ja.md"] {
        let d = read(rel);
        for needle in ["self-declared", "remotes =", "push.toml"] {
            assert!(d.contains(needle), "{rel} must contain `{needle}`");
        }
    }
    assert!(
        read("crates/fde/README.ja.md").contains("事後レビュー"),
        "README.ja.md must contain 事後レビュー"
    );
}

#[test]
fn design_doc_has_ruling_s7_with_both_quotes() {
    let d = read("docs/DESIGN-fde-autonomous-run.md");
    assert!(
        d.lines().any(|l| l.starts_with('#') && l.contains("S7")),
        "DESIGN-fde-autonomous-run.md must have a heading containing S7"
    );
    for q in [
        "pushの判断は人間でなく、AIに移譲する",
        "同意するも廃止し、すべて同意する。処理はつづける、結果に対して人間がレビューし、修正いや意見をする方式にする",
    ] {
        assert!(d.contains(q), "S7 must quote verbatim: {q}");
    }
}
