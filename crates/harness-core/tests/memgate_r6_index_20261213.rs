#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R6): the `MEMORY.md` index is exempt from the
//! classification check but every non-empty line must be a link line (one
//! leading `# ` heading allowed on the first line only).
//!
//! Proves: conforming indexes allowed; each violating shape denied with the
//! 1-based line number in the reason; only the exact name `MEMORY.md` directly
//! in the memory dir is exempt.
//!
//! DOES NOT PROVE: the 10 KB ratchet applied to the index (R7).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn fixture(tag: &str) -> Fx {
    let f = Fx::new(tag);
    f.seed("a.md", &classified("doc docs/GLOSSARY.md"));
    f.seed("b.md", &classified("doc docs/GLOSSARY.md"));
    f.seed("notes.txt", "n\n");
    f
}

fn idx_deny(tag: &str, content: &str) -> V {
    let f = fixture(tag);
    let v = f.write_mem("MEMORY.md", content);
    assert_deny(&v, &format!("index {content:?}"));
    v
}

#[test]
fn link_only_index_is_allowed_without_enforced_by() {
    let f = fixture("r6-ok");
    assert_allow(
        &f.write_mem(
            "MEMORY.md",
            "- [A](a.md)\n\n- [B](b.md) - description text\n",
        ),
        "link-only index",
    );
}

#[test]
fn one_leading_heading_is_allowed() {
    let f = fixture("r6-h1");
    let c = "# Memory index (full rulings: docs/rulings.md)\n- [A](a.md) - d\n- [B](b.md)\n";
    assert_allow(&f.write_mem("MEMORY.md", c), "leading `# ` heading");
}

#[test]
fn second_h1_is_denied() {
    idx_deny("r6-h1h1", "# H\n# H2\n- [A](a.md)\n");
}
#[test]
fn heading_not_on_first_line_is_denied() {
    idx_deny("r6-hlate", "- [A](a.md)\n# H\n");
}
#[test]
fn h2_heading_is_denied() {
    idx_deny("r6-h2", "## H\n- [A](a.md)\n");
}
#[test]
fn paragraph_line_is_denied() {
    idx_deny("r6-para", "Some paragraph\n- [A](a.md)\n");
}
#[test]
fn link_to_missing_file_is_denied() {
    idx_deny("r6-missing", "- [X](missing.md)\n");
}
#[test]
fn link_with_slash_in_target_is_denied() {
    idx_deny("r6-slash", "- [X](sub/x.md)\n");
}
#[test]
fn link_to_non_md_is_denied() {
    idx_deny("r6-nonmd", "- [N](notes.txt)\n");
}
#[test]
fn link_to_the_index_itself_is_denied() {
    idx_deny("r6-self", "- [S](MEMORY.md)\n");
}
#[test]
fn non_empty_body_without_any_link_is_denied() {
    idx_deny("r6-nolink", "just text\n");
}

#[test]
fn deny_reason_names_the_offending_line_number() {
    let v = idx_deny(
        "r6-lineno",
        "# H\n- [A](a.md)\nbad line here\n- [B](b.md)\n",
    );
    assert!(
        v.reason().contains('3'),
        "reason must cite line 3: {}",
        v.reason()
    );
}

#[test]
fn only_exact_memory_md_in_the_memory_root_is_exempt() {
    let f = fixture("r6-exempt");
    let idx_like = "- [A](a.md)\n";
    for name in ["memory.md", "MEMORY.md.bak", "notes/MEMORY.md"] {
        let v = f.write_mem(name, idx_like);
        assert_deny(
            &v,
            &format!("{name} is a normal memory file / non-.md => classification required"),
        );
    }
}
