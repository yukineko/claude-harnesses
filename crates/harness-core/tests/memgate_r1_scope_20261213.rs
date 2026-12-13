#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R1): which tool calls memgate inspects.
//!
//! Proves (black-box, through the built `memgate gate` binary): only
//! Write/Edit/MultiEdit/NotebookEdit targets under
//! `<home>/.claude/projects/<slug>/memory/` are inspected, under every path
//! spelling listed in the spec; everything else exits 0 with no output;
//! NotebookEdit into the memory dir is always denied; hooks.json matches
//! exactly the four file tools and not Bash.
//!
//! DOES NOT PROVE: `CLAUDE_CONFIG_DIR` relocation behaviour (declared out of
//! scope; only the docstring/README wording is grep-checked).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn bad_body() -> &'static str {
    // No frontmatter at all: inspected => deny; not inspected => silent.
    "just a note, no classification\n"
}

#[test]
fn conforming_write_into_memory_is_allowed_and_same_body_in_repo_is_silent() {
    let f = Fx::new("r1-basic");
    let body = classified("doc docs/GLOSSARY.md");
    assert_allow(&f.write_mem("a.md", &body), "conforming memory write");
    let repo_doc = f.repo.join("docs/a.md").to_string_lossy().into_owned();
    let v = f.write(&repo_doc, &body);
    assert!(
        matches!(v, V::Silent),
        "repo write must be silent, got {v:?}"
    );
    let v = f.write(&repo_doc, bad_body());
    assert!(
        matches!(v, V::Silent),
        "non-memory path is out of scope even with a bad body, got {v:?}"
    );
}

#[test]
fn every_spelling_of_the_memory_path_is_inspected() {
    let f = Fx::new("r1-spell");
    let home = f.home.to_string_lossy().into_owned();
    let slug = f.slug.clone();
    std::os::unix::fs::symlink(&f.mem, f.base.join("lnk")).unwrap();
    let spellings: Vec<String> = vec![
        format!("~/.claude/projects/{slug}/memory/a.md"),
        format!("{home}/.claude/projects/{slug}/memory/./a.md"),
        format!("{home}/.claude/projects/{slug}/memory//a.md"),
        format!("{home}/.claude/projects/{slug}/memory/../memory/a.md"),
        // case-insensitive over the WHOLE path including home
        format!("{home}/.CLAUDE/Projects/{slug}/MEMORY/a.md"),
        home.to_uppercase() + &format!("/.claude/projects/{slug}/memory/a.md"),
        // through a symlink that resolves into the memory dir
        format!("{}/lnk/a.md", f.base.to_string_lossy()),
    ];
    assert!(!spellings.is_empty());
    for p in &spellings {
        let v = f.write(p, bad_body());
        assert_deny(&v, &format!("spelling {p}"));
    }
}

#[test]
fn notebook_edit_into_memory_is_always_denied_and_in_repo_is_out_of_scope() {
    let f = Fx::new("r1-nb");
    let v = f.run(
        "NotebookEdit",
        serde_json::json!({"notebook_path": f.m("a.md"), "new_source": "x"}),
    );
    assert_deny(&v, "NotebookEdit into memory dir");
    let nb = f.repo.join("n.ipynb").to_string_lossy().into_owned();
    let v = f.run(
        "NotebookEdit",
        serde_json::json!({"notebook_path": nb, "new_source": "x"}),
    );
    assert!(
        matches!(v, V::Silent),
        "repo notebook must be silent, got {v:?}"
    );
}

#[test]
fn bash_and_non_memory_project_files_are_not_inspected() {
    let f = Fx::new("r1-bash");
    let v = f.run(
        "Bash",
        serde_json::json!({"command": format!("echo x > {}", f.m("a.md"))}),
    );
    assert!(
        matches!(v, V::Silent),
        "memgate must not look at Bash, got {v:?}"
    );
    let sess = f
        .home
        .join(".claude/projects")
        .join(&f.slug)
        .join("sess.jsonl")
        .to_string_lossy()
        .into_owned();
    let v = f.write(&sess, bad_body());
    assert!(
        matches!(v, V::Silent),
        "a project-dir file outside memory/ is out of scope, got {v:?}"
    );
}

#[test]
fn hooks_json_matches_exactly_the_four_file_tools_and_not_bash() {
    let p = workspace_root().join("crates/memgate/hooks/hooks.json");
    let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let arr = v["hooks"]["PreToolUse"]
        .as_array()
        .expect("PreToolUse array");
    assert!(!arr.is_empty(), "at least one PreToolUse entry");
    let matchers: Vec<&str> = arr.iter().filter_map(|e| e["matcher"].as_str()).collect();
    assert!(
        matchers.contains(&"Write|Edit|MultiEdit|NotebookEdit"),
        "{matchers:?}"
    );
    for m in &matchers {
        assert!(!m.contains("Bash"), "matcher must not include Bash: {m}");
    }
    assert!(
        text.contains("memgate gate"),
        "hook command must invoke `memgate gate`"
    );
}

#[test]
fn config_dir_out_of_scope_is_stated_in_docstring_and_readme() {
    let root = workspace_root();
    for rel in ["crates/memgate/src/main.rs", "crates/memgate/README.ja.md"] {
        let t = std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert!(
            t.contains("CLAUDE_CONFIG_DIR"),
            "{rel} must mention CLAUDE_CONFIG_DIR"
        );
    }
}
