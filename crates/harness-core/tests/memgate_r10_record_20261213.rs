#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (spec harness-memgate R10): every deny / ask / allow writes exactly one
//! memgate verdict line to the usage log (`HARNESS_USAGE_DIR`), with a rule
//! token naming the violation; a failing usage log never changes the verdict;
//! a deny leaves a block record from which the target path and the violation
//! kind can be recovered.
//!
//! Proves: exactly-one verdict line per call for allow / deny / ask, rule
//! tokens `missing-enforced-by`, `total-ratchet`, `index-line`, `existence`,
//! `undetermined`; verdict identical with an unwritable usage dir; a state
//! file under HOME (outside the memory dir) containing the denied path and
//! rule.
//!
//! DOES NOT PROVE: independence from harness-dodc3 (a design property; the
//! tests only prove one verdict line per call); the on-disk shape of the block
//! record (the spec names no path, so the check scans HOME for any file).

#[path = "support/memgate_fx.rs"]
mod fx;
use fx::*;

fn one(f: &Fx, outcome: &str, rule: Option<&str>) {
    let lines = f.verdict_lines();
    assert_eq!(
        lines.len(),
        1,
        "exactly one memgate verdict line, got {lines:?}"
    );
    let l = &lines[0];
    assert_eq!(l["outcome"], outcome, "{l}");
    assert_eq!(l["kind"], "pretooluse", "{l}");
    if let Some(r) = rule {
        assert_eq!(l["rule"], r, "{l}");
    }
}

#[test]
fn allow_writes_one_allow_line() {
    let f = Fx::new("r10-allow");
    assert_allow(
        &f.write_mem("a.md", &classified("doc docs/GLOSSARY.md")),
        "allow",
    );
    one(&f, "allow", None);
}

#[test]
fn missing_classification_deny_writes_one_deny_line_with_rule() {
    let f = Fx::new("r10-missing");
    assert_deny(&f.write_mem("a.md", &with_meta("")), "deny");
    one(&f, "deny", Some("missing-enforced-by"));
}

#[test]
fn ratchet_deny_rule_is_total_ratchet() {
    let f = Fx::new("r10-ratchet");
    f.seed("pad.md", &"p".repeat(12000));
    assert_deny(&f.write_mem("a.md", &classified_sized(300)), "deny");
    one(&f, "deny", Some("total-ratchet"));
}

#[test]
fn index_deny_rule_is_index_line() {
    let f = Fx::new("r10-index");
    assert_deny(&f.write_mem("MEMORY.md", "not a link line\n"), "deny");
    one(&f, "deny", Some("index-line"));
}

#[test]
fn existence_deny_rule_is_existence() {
    let f = Fx::new("r10-exist");
    assert_deny(
        &f.write_mem("a.md", &classified("doc docs/nosuch.md")),
        "deny",
    );
    one(&f, "deny", Some("existence"));
}

#[test]
fn undetermined_deny_rule_is_undetermined() {
    let f = Fx::new("r10-undet");
    let v = f.run("Write", serde_json::json!({"content": "x"}));
    assert_deny(&v, "deny");
    one(&f, "deny", Some("undetermined"));
}

#[test]
fn ask_writes_one_ask_line() {
    let f = Fx::new("r10-ask");
    let plain = f.base.join("plain");
    std::fs::create_dir_all(&plain).unwrap();
    let v = f.run_in(
        &plain,
        "Write",
        serde_json::json!({"file_path": f.m("a.md"), "content": classified("doc docs/GLOSSARY.md")}),
    );
    assert_ask(&v, "ask");
    one(&f, "ask", None);
}

#[test]
fn unwritable_usage_log_does_not_change_the_verdict() {
    let f = Fx::new("r10-nolog");
    // A usage dir that cannot be created: its parent is a regular file.
    let blocker = f.base.join("afile");
    std::fs::write(&blocker, "x").unwrap();
    let bad_usage = blocker.join("usage");
    let deny_in = serde_json::json!({
        "cwd": f.repo, "hook_event_name": "PreToolUse", "tool_name": "Write",
        "tool_input": {"file_path": f.m("a.md"), "content": with_meta("")}
    })
    .to_string();
    let allow_in = serde_json::json!({
        "cwd": f.repo, "hook_event_name": "PreToolUse", "tool_name": "Write",
        "tool_input": {"file_path": f.m("b.md"), "content": classified("doc docs/GLOSSARY.md")}
    })
    .to_string();
    let good = f.run_raw_env(&deny_in, &f.repo, Some(&f.usage));
    let bad = f.run_raw_env(&deny_in, &f.repo, Some(&bad_usage));
    assert_eq!(good.0, bad.0, "exit code must not depend on the usage log");
    assert_eq!(good.1, bad.1, "stdout must not depend on the usage log");
    assert!(
        V::parse(bad.0, &bad.1, &bad.2).is_deny(),
        "still a deny: {bad:?}"
    );
    let good = f.run_raw_env(&allow_in, &f.repo, Some(&f.usage));
    let bad = f.run_raw_env(&allow_in, &f.repo, Some(&bad_usage));
    assert_eq!(good.0, bad.0);
    assert_eq!(good.1, bad.1);
    assert!(V::parse(bad.0, &bad.1, &bad.2).is_allow());
}

fn files_under(d: &std::path::Path, skip: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.starts_with(skip) {
            continue;
        }
        if p.is_dir() {
            files_under(&p, skip, out);
        } else {
            out.push(p);
        }
    }
}

#[test]
fn deny_leaves_a_block_record_with_path_and_violation_kind() {
    let f = Fx::new("r10-blockrec");
    let target = f.m("a.md");
    assert_deny(&f.write(&target, &with_meta("")), "deny");
    let mut files = Vec::new();
    let projects = f.home.join(".claude/projects");
    files_under(&f.home, &projects, &mut files);
    assert!(!files.is_empty(), "no state file was written under HOME");
    let hit = files.iter().any(|p| {
        std::fs::read_to_string(p)
            .map(|t| t.contains(&target) && t.contains("missing-enforced-by"))
            .unwrap_or(false)
    });
    assert!(
        hit,
        "no state file under HOME records both the denied path and the violation kind; files: {files:?}"
    );
}
