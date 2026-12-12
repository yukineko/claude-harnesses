#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R3): S4 `enforced_by` / superseded classification.
//!
//! Proves: each malformed-classification shape is denied (one test per shape,
//! so deleting/inverting one branch of the implementation fails a distinct
//! test); the deny reason names every vocabulary key plus the file name; the
//! accepted forms (space or colon separator, single value or list, extra
//! metadata keys, superseded+supersedes) and two existing-format memory files
//! are allowed; GLOSSARY/DESIGN text carries the new vocabulary.
//!
//! DOES NOT PROVE: that a cited mechanism actually enforces anything (R11),
//! existence checks (R4, separate file), or the mutation kill-rate itself
//! (that needs the implementation; the one-test-per-branch split is what makes
//! it measurable).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn deny_with_vocab(name: &str, content: &str) {
    let f = Fx::new("r3");
    f.seed("ask-policy.md", &classified("doc docs/GLOSSARY.md"));
    let v = f.write_mem(name, content);
    assert_deny(&v, &format!("{name}: {content:?}"));
    let r = v.reason();
    for k in ["mechanism", "backlog", "doc", "superseded", "supersedes"] {
        assert!(r.contains(k), "deny reason must name `{k}`: {r}");
    }
    assert!(
        r.contains(name),
        "deny reason must name the file {name}: {r}"
    );
}

macro_rules! deny_case {
    ($test:ident, $content:expr) => {
        #[test]
        fn $test() {
            deny_with_vocab("a.md", &$content);
        }
    };
}

deny_case!(no_frontmatter, "plain body\n".to_string());
deny_case!(empty_body_zero_bytes, String::new());
deny_case!(
    no_closing_delimiter,
    "---\nname: t\nmetadata:\n  enforced_by: doc docs/GLOSSARY.md\nbody\n".to_string()
);
deny_case!(
    unparseable_frontmatter,
    "---\nname: [unclosed\nmetadata: {\n---\nbody\n".to_string()
);
deny_case!(neither_enforced_by_nor_superseded, with_meta(""));
deny_case!(empty_enforced_by_list, with_meta("  enforced_by: []\n"));
deny_case!(unknown_kind, with_meta("  enforced_by: rule:x\n"));
deny_case!(
    empty_mechanism_target,
    with_meta("  enforced_by: mechanism:\n")
);
deny_case!(backlog_not_8_hex, with_meta("  enforced_by: backlog:abc\n"));
deny_case!(
    doc_absolute_path,
    with_meta("  enforced_by: doc:/abs/x.md\n")
);
deny_case!(doc_dotdot_path, with_meta("  enforced_by: doc:../x.md\n"));
deny_case!(
    status_outside_s4_values,
    with_meta("  enforced_by: doc docs/GLOSSARY.md\n  status: foo\n")
);
deny_case!(
    superseded_without_supersedes,
    with_meta("  status: superseded\n")
);
deny_case!(
    superseded_with_empty_supersedes,
    with_meta("  status: superseded\n  supersedes: []\n")
);
deny_case!(
    duplicate_enforced_by_key,
    with_meta("  enforced_by: doc docs/GLOSSARY.md\n  enforced_by: doc docs/x.md\n")
);
deny_case!(
    toplevel_enforced_by_not_in_metadata,
    "---\nname: t\ndescription: d\nenforced_by: doc docs/GLOSSARY.md\nmetadata:\n  type: feedback\n---\nbody\n".to_string()
);

#[test]
fn placeholder_targets_are_denied_case_insensitively() {
    let list = [
        "todo", "tbd", "none", "n/a", "unknown", "-", "?", "TODO", "None", "N/A",
    ];
    assert!(!list.is_empty());
    for ph in list {
        for kind in ["mechanism", "doc"] {
            let f = Fx::new("r3-ph");
            let v = f.write_mem("a.md", &with_meta(&format!("  enforced_by: {kind}:{ph}\n")));
            assert_deny(&v, &format!("{kind}:{ph}"));
        }
    }
}

#[test]
fn accepted_forms_are_allowed() {
    let f = Fx::new("r3-pass");
    f.seed("ask-policy.md", &classified("doc docs/GLOSSARY.md"));
    let cases: Vec<(&str, String)> = vec![
        ("doc heading not checked", classified("doc docs/x.md#no-such-heading")),
        ("mechanism path:line", classified("mechanism:crates/modelguard/src/main.rs:1")),
        ("mechanism hook name", classified("mechanism:modelguard gate")),
        ("backlog id", classified("backlog:cf02732d")),
        ("doc colon", classified("doc:docs/GLOSSARY.md")),
        ("space separator", classified("mechanism scripts/check-worktree-isolation.py")),
        (
            "mixed list",
            with_meta("  enforced_by:\n    - doc:docs/GLOSSARY.md\n    - mechanism:modelguard gate\n    - backlog:cf02732d\n"),
        ),
        (
            "superseded",
            with_meta("  status: superseded\n  supersedes: [ask-policy]\n"),
        ),
        (
            "extra tool-written keys survive",
            with_meta("  modified: 2026-12-13\n  originSessionId: abc\n  node_type: memory\n  enforced_by: doc docs/GLOSSARY.md\n"),
        ),
    ];
    assert!(!cases.is_empty());
    for (what, body) in &cases {
        let g = Fx::new("r3-pass1");
        g.seed("ask-policy.md", &classified("doc docs/GLOSSARY.md"));
        assert_allow(&g.write_mem("a.md", body), what);
    }
    drop(f);
}

#[test]
fn existing_format_memory_files_and_index_rewritten_unchanged_are_allowed() {
    let f = Fx::new("r3-compat");
    let wt = "---\nname: worktree-only\ndescription: Never edit/commit in main tree; use a worktree; merge then delete\nmetadata:\n  type: feedback\n  enforced_by: mechanism scripts/check-worktree-isolation.py\n---\nMain tree = merge only. Work in .harness-worktrees. See CLAUDE.md s8.\n";
    let sm = "---\nname: session-master-member\ndescription: Same-repo sessions: members queue push/rollout to master\nmetadata:\n  type: feedback\n  enforced_by: doc docs/rulings.md#session-master-member-orchestration\n---\nMembers may merge locally; only master pushes/rolls out. Skill: session-master.\n";
    let idx = "# Memory index (full rulings: docs/rulings.md)\n\n- [worktree-only](worktree-only.md) - Never edit in main tree\n- [session-master-member](session-master-member.md) - members queue to master\n";
    f.seed("worktree-only.md", wt);
    f.seed("session-master-member.md", sm);
    f.seed("MEMORY.md", idx);
    assert_allow(
        &f.write_mem("worktree-only.md", wt),
        "worktree-only.md unchanged",
    );
    assert_allow(
        &f.write_mem("session-master-member.md", sm),
        "session-master-member.md unchanged",
    );
    assert_allow(&f.write_mem("MEMORY.md", idx), "MEMORY.md unchanged");
}

#[test]
fn glossary_line_and_design_section_carry_the_new_vocabulary() {
    let root = workspace_root();
    let g = std::fs::read_to_string(root.join("docs/GLOSSARY.md")).unwrap();
    let line = g
        .lines()
        .find(|l| l.contains("memory frontmatter"))
        .expect("GLOSSARY has a `memory frontmatter` line");
    assert!(line.contains("enforced_by"), "{line}");
    assert!(line.contains("<kind>:<target>"), "{line}");
    assert!(line.contains("metadata"), "{line}");
    assert!(!line.contains("enforcement"), "{line}");
    let d = std::fs::read_to_string(root.join("docs/DESIGN-autonomous-harness.md")).unwrap();
    let at = d
        .find("### memory frontmatter")
        .expect("DESIGN frontmatter section");
    let sect: String = d[at..].lines().take(25).collect::<Vec<_>>().join("\n");
    assert!(
        sect.contains("<kind>:<target>"),
        "DESIGN section lacks <kind>:<target>:\n{sect}"
    );
    assert!(
        sect.contains("metadata"),
        "DESIGN section lacks `metadata`:\n{sect}"
    );
    assert!(!sect.contains("enforcement:"), "{sect}");
}
