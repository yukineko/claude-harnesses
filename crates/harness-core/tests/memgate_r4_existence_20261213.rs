#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R4): existence checks of the declared
//! classification. Existing targets pass, missing ones deny, and when the
//! repo cannot be established (slug mismatch, cwd outside git, unreadable
//! `.backlog`) the answer is `ask` -- never allow.
//!
//! Proves: per-kind existence (doc path, mechanism file, `file:LINE` within the
//! line count, hook/crate name, backlog id in tasks.toml or tasks.done.toml,
//! supersedes target in the same memory dir); ask on each unresolvable case;
//! supersedes needs no repo; a linked-worktree cwd resolves to the main tree.
//!
//! DOES NOT PROVE: that a doc heading exists (explicitly unchecked), TOCTOU
//! behaviour (documented limit, R11).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn passes(by: &str) {
    let f = Fx::new("r4-pass");
    assert_allow(&f.write_mem("a.md", &classified(by)), by);
}
fn denied(by: &str) {
    let f = Fx::new("r4-deny");
    assert_deny(&f.write_mem("a.md", &classified(by)), by);
}

#[test]
fn existing_targets_pass() {
    for by in [
        "doc docs/GLOSSARY.md",
        "doc docs/x.md#no-such-heading",
        "mechanism scripts/check-worktree-isolation.py",
        "mechanism:crates/modelguard/src/main.rs:5",
        "mechanism:modelguard gate",
        "backlog:cf02732d",
        "backlog:d0de1234",
    ] {
        passes(by);
    }
}

#[test]
fn backlog_id_only_in_done_file_passes() {
    passes("backlog:d0de1234");
}

#[test]
fn missing_backlog_id_is_denied() {
    denied("backlog:deadbeef");
}
#[test]
fn missing_doc_is_denied() {
    denied("doc docs/nosuch.md#h");
}
#[test]
fn missing_mechanism_file_is_denied() {
    denied("mechanism:scripts/no-such-file.py");
}
#[test]
fn line_beyond_file_length_is_denied() {
    denied("mechanism:crates/modelguard/src/main.rs:99999");
}
#[test]
fn unknown_crate_hook_name_is_denied() {
    denied("mechanism:nosuchcrate gate");
}

#[test]
fn supersedes_target_must_exist_in_the_same_memory_dir() {
    let f = Fx::new("r4-sup");
    f.seed("ask-policy.md", &classified("doc docs/GLOSSARY.md"));
    let ok = with_meta("  status: superseded\n  supersedes: [ask-policy]\n");
    assert_allow(&f.write_mem("a.md", &ok), "supersedes name without .md");
    let ok2 = with_meta("  status: superseded\n  supersedes: [ask-policy.md]\n");
    assert_allow(&f.write_mem("b.md", &ok2), "supersedes name with .md");
    let bad = with_meta("  status: superseded\n  supersedes: [nope]\n");
    assert_deny(&f.write_mem("c.md", &bad), "supersedes missing target");
}

#[test]
fn supersedes_needs_no_repo_so_plain_cwd_is_not_ask() {
    let f = Fx::new("r4-sup-norepo");
    f.seed("ask-policy.md", &classified("doc docs/GLOSSARY.md"));
    let plain = f.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let body = with_meta("  status: superseded\n  supersedes: [ask-policy]\n");
    let v = f.run_in(
        &plain,
        "Write",
        serde_json::json!({"file_path": f.m("a.md"), "content": body}),
    );
    assert_allow(&v, "supersedes check is repo-independent");
}

fn assert_ask_not_allow(v: &V, what: &str) {
    assert_ask(v, what);
    assert!(
        v.reason().contains("確認"),
        "{what}: ask reason must say existence could not be confirmed (確認): {}",
        v.reason()
    );
}

#[test]
fn slug_mismatch_cwd_in_other_repo_asks() {
    let f = Fx::new("r4-ask-other");
    let other = f.base.join("other-repo");
    std::fs::create_dir_all(&other).unwrap();
    let st = std::process::Command::new("git")
        .args(["init", "-q"])
        .current_dir(&other)
        .status()
        .unwrap();
    assert!(st.success());
    let v = f.run_in(
        &other.canonicalize().unwrap(),
        "Write",
        serde_json::json!({"file_path": f.m("a.md"), "content": classified("doc docs/GLOSSARY.md")}),
    );
    assert_ask_not_allow(&v, "cwd is a different repo than the memory slug");
}

#[test]
fn memory_dir_of_another_slug_asks() {
    let f = Fx::new("r4-ask-slug");
    let other = f.other_mem();
    let p = other.join("a.md").to_string_lossy().into_owned();
    let v = f.write(&p, &classified("doc docs/GLOSSARY.md"));
    assert_ask_not_allow(&v, "memory dir slug differs from cwd repo slug");
}

#[test]
fn cwd_outside_git_asks() {
    let f = Fx::new("r4-ask-nogit");
    let plain = f.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let v = f.run_in(
        &plain,
        "Write",
        serde_json::json!({"file_path": f.m("a.md"), "content": classified("doc docs/GLOSSARY.md")}),
    );
    assert_ask_not_allow(&v, "cwd not under git");
}

#[test]
fn unreadable_backlog_asks() {
    let f = Fx::new("r4-ask-backlog");
    f.chmod(&f.repo.join(".backlog/tasks.toml"), 0o000);
    f.chmod(&f.repo.join(".backlog/tasks.done.toml"), 0o000);
    let v = f.write_mem("a.md", &classified("backlog:cf02732d"));
    assert_ask_not_allow(&v, ".backlog unreadable");
}

#[test]
fn linked_worktree_cwd_resolves_to_the_main_tree_slug() {
    let f = Fx::new("r4-wt");
    let wt = f.base.join("wt");
    let st = std::process::Command::new("git")
        .args(["worktree", "add", "-q", "-b", "side"])
        .arg(&wt)
        .current_dir(&f.repo)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(st.success(), "git worktree add");
    let wt = wt.canonicalize().unwrap();
    let ok = f.run_in(
        &wt,
        "Write",
        serde_json::json!({"file_path": f.m("a.md"), "content": classified("doc docs/GLOSSARY.md")}),
    );
    assert_allow(&ok, "existing doc, cwd = linked worktree");
    let bad = f.run_in(
        &wt,
        "Write",
        serde_json::json!({"file_path": f.m("b.md"), "content": classified("doc docs/nosuch.md")}),
    );
    assert_deny(
        &bad,
        "missing doc, cwd = linked worktree (check ran, not ask)",
    );
}
