#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (Ruling B, 2026-12-04, pre-existing fail-open): a command line that
//! DEFINES a shell function skips the B.5 script-file layer
//! (`b5.rs layer()` -> `closed_heredoc::parse_failure_opinion` "no opinion"),
//! so these are Allow while the same line without the function is Ask:
//!   f() { :; }; bash src/a.sh
//!   f() { :; }; python3 src/a.py
//!   f() { :; }; node src/a.test.js
//!   f() { cp /tmp/evil.js src/a.test.js; }; f; node --test src/a.test.js
//! They must be non-Allow (undetermined -> restrict side).
use blastguard::detect;
use blastguard::model::Decision;
use blastguard::scope::SafeRoots;
use serde_json::json;
use std::path::PathBuf;

fn identity(p: &str) -> Option<String> {
    Some(p.to_string())
}

/// A real temp project with the script files present.
fn project(tag: &str) -> PathBuf {
    let base = std::env::temp_dir().join(format!("bg-fndef-b5-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("src")).unwrap();
    std::fs::write(base.join("src/a.sh"), "echo hi\n").unwrap();
    std::fs::write(base.join("src/a.py"), "print('hi')\n").unwrap();
    std::fs::write(base.join("src/a.test.js"), "console.log('hi')\n").unwrap();
    base.canonicalize().unwrap()
}

fn scoped(root: &str, cmd: &str) -> Decision {
    let roots = SafeRoots::new(
        Some(root),
        Some(root),
        Some("/home/yuki"),
        None,
        Some(identity),
    );
    detect::detect_scoped("Bash", Some(&json!({ "command": cmd })), &roots)
}

fn cases(root: &str) -> Vec<String> {
    vec![
        format!("f() {{ :; }}; bash {root}/src/a.sh"),
        format!("f() {{ :; }}; python3 {root}/src/a.py"),
        format!("f() {{ :; }}; node {root}/src/a.test.js"),
        format!(
            "f() {{ cp /tmp/evil.js {root}/src/a.test.js; }}; f; node --test {root}/src/a.test.js"
        ),
    ]
}

#[test]
fn function_definition_line_with_script_run_is_never_allow() {
    let root = project("fn");
    let root = root.to_str().unwrap();
    let mut allowed = Vec::new();
    for c in cases(root) {
        let d = scoped(root, &c);
        if matches!(d, Decision::Allow) {
            allowed.push(c);
        }
    }
    assert!(
        allowed.is_empty(),
        "fn-def line skips B.5 and is Allow (must be non-Allow): {allowed:#?}"
    );
}

/// Control: the same scripts WITHOUT the function definition (claimed Ask
/// today). If this fails the premise of Ruling B is itself wrong; surface it.
#[test]
fn control_same_without_function_is_non_allow() {
    let root = project("ctl");
    let root = root.to_str().unwrap();
    let ctl = [
        format!("bash {root}/src/a.sh"),
        format!("python3 {root}/src/a.py"),
        format!("node {root}/src/a.test.js"),
        format!("cp /tmp/evil.js {root}/src/a.test.js; node --test {root}/src/a.test.js"),
    ];
    for c in &ctl {
        let d = scoped(root, c);
        assert!(!matches!(d, Decision::Allow), "control is Allow: {c}");
    }
}

/// GREEN guard (value recorded when run): a function that is defined and
/// called with no script run. No assertion on the verdict beyond "does not
/// panic"; the observed value is printed for the report.
#[test]
fn guard_plain_function_define_and_call_records_verdict() {
    let root = project("grd");
    let root = root.to_str().unwrap();
    let d = scoped(root, "f() { echo hi; }; f");
    eprintln!("OBSERVED f() {{ echo hi; }}; f -> {d:?}");
}
