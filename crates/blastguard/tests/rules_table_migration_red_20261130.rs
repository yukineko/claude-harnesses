//! RED repro: blastguard's pre-existing `src/detect/` code was never migrated
//! to data rule tables (rulings 2026-11-29/30: rules are data — parser ->
//! shared expansion lib -> data rule tables; code only as a stated exception;
//! no per-shape functions).
//!
//! WHAT THIS PROVES: one known per-shape function is still code.
//! `fn is_empty_ack_pager_assignment` (src/detect/readonly.rs, merged in
//! dd9d3e31) exempts only the literal `ACK_PAGER=` and is not a table row.
//! `behaviour_*` pins today's verdict (passes); `exemption_is_a_table_row_*`
//! and `shape_function_is_gone` are RED until the exemption becomes a row.
//!
//! The neighbouring table is `EXEC_ENV_VARS` (src/detect/executors.rs): the
//! env vars whose value is run as a command. `ACK_PAGER` is ALREADY a row
//! there, so its mere presence proves nothing; what has no table is the
//! value-conditional exemption ("empty value names no pager"). This test
//! therefore requires a `const ...: &[` table whose name contains `EXEMPT`
//! and whose body names `ACK_PAGER` (the exact table name is a proposal, not
//! a ruling; rename it here when the migration picks another).
//!
//! WHAT THIS DOES NOT PROVE: that the rest of `src/detect/` (134 files,
//! 81,280 lines, 2,428 fns, measured 2026-11-30 at 3a68ced1a) is or is not
//! migrated. One function is a sample, not the inventory; the inventory of
//! remaining shape functions is the first step of the backlog item.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_home(tag: &str) -> Home {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-rulesmig-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    Home(dir)
}

fn decide(command: &str, home: &Home, subagent: bool) -> String {
    let mut p = serde_json::json!({
        "session_id": "rules-table-migration-red-20261130",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home.0)
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

/// Concatenate every `.rs` file under `src/` (recursively) so the source scans
/// below see the whole crate. An unreadable tree panics (cannot determine is
/// not a pass).
fn read_src(dir: &std::path::Path, out: &mut String) {
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            read_src(&p, out);
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push_str(&std::fs::read_to_string(&p).unwrap());
            out.push('\n');
        }
    }
}

fn all_src() -> String {
    let mut s = String::new();
    read_src(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut s,
    );
    assert!(
        s.contains("EXEC_ENV_VARS"),
        "source scan read the wrong tree"
    );
    s
}

#[test]
fn behaviour_empty_ack_pager_is_allow_nonempty_is_not() {
    let home = unique_home("beh");
    for subagent in [false, true] {
        assert_eq!(
            decide("ACK_PAGER= ack pat .githooks/pre-commit", &home, subagent),
            "allow",
            "empty ACK_PAGER verdict changed (subagent={subagent})"
        );
        // Policy 2026-12-11 sec 0: a plain (non-complex) line that reads a
        // protected file and writes nothing is Allow.
        let d = decide("ACK_PAGER=sh ack pat .githooks/pre-commit", &home, subagent);
        assert_eq!(d, "allow", "ACK_PAGER=sh verdict (subagent={subagent})");
    }
}

#[test]
fn exemption_is_a_table_row_naming_ack_pager() {
    let src = all_src();
    let mut found = false;
    for (i, _) in src.match_indices("const ") {
        let rest = &src[i + 6..];
        let Some(colon) = rest.find(':') else {
            continue;
        };
        let name = rest[..colon].trim();
        if !name.contains("EXEMPT")
            || !rest[colon..]
                .trim_start_matches(':')
                .trim_start()
                .starts_with("&[")
        {
            continue;
        }
        let body_end = rest.find("];").unwrap_or(rest.len());
        if rest[..body_end].contains("ACK_PAGER") {
            found = true;
        }
    }
    assert!(
        found,
        "no `const *EXEMPT*: &[..]` table names ACK_PAGER: the empty-value \
         exemption is still the function is_empty_ack_pager_assignment, not a row"
    );
}

#[test]
fn shape_function_is_gone() {
    assert!(
        !all_src().contains("fn is_empty_ack_pager_assignment"),
        "`fn is_empty_ack_pager_assignment` still exists in crates/blastguard/src \
         (src/detect/readonly.rs): a per-shape function, not a data row"
    );
}
