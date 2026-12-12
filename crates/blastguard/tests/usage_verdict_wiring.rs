#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! R2 (harness-wave1): blastguard records its Deny/Ask verdicts to the usage
//! log (`name="blastguard"`, outcome, non-empty rule); Allow records exactly one allow line (superseded by the
//! ratified spec harness-dodc3 R2: allow is recorded).
//! The Allow test is paired with a Deny control on the SAME harness, so
//! "no line" cannot be a harness that never records.

#[path = "support/bounded.rs"]
mod bounded;

use std::path::Path;
use std::process::{Command, Stdio};

/// Run the hook for a Bash `command`; return the blastguard lines written to
/// `usage`. HOME / TMPDIR / usage are all under `base`.
fn run(base: &Path, usage: &Path, command: &str) -> Vec<serde_json::Value> {
    let home = base.join("home");
    let cwd = base.join("proj");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&cwd).unwrap();
    std::fs::create_dir_all(base.join("tmpdir")).unwrap();
    let p = serde_json::json!({
        "session_id": "usage-verdict-r2",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", base.join("store"))
        .env("HARNESS_USAGE_DIR", usage)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(out.status.success(), "hook exited {:?}", out.status);
    let mut lines = Vec::new();
    if let Ok(rd) = std::fs::read_dir(usage) {
        for e in rd {
            let path = e.unwrap().path();
            if path.extension().and_then(|x| x.to_str()) == Some("jsonl") {
                for l in std::fs::read_to_string(&path).unwrap().lines() {
                    lines.push(serde_json::from_str::<serde_json::Value>(l).unwrap());
                }
            }
        }
    }
    lines
        .into_iter()
        .filter(|v| v["name"] == "blastguard" && v["outcome"] != "invoked")
        .collect()
}

#[test]
fn rm_rf_root_records_a_blastguard_deny_line_with_a_rule() {
    let tmp = tempfile::tempdir().unwrap();
    let usage = tmp.path().join("usage");
    let lines = run(tmp.path(), &usage, "rm -rf /");
    let deny: Vec<_> = lines.iter().filter(|v| v["outcome"] == "deny").collect();
    assert_eq!(deny.len(), 1, "exactly one blastguard deny line: {lines:?}");
    let rule = deny[0]["rule"]
        .as_str()
        .unwrap_or_else(|| panic!("deny line must carry a string rule: {:?}", deny[0]));
    assert!(!rule.is_empty(), "rule must be non-empty");
    assert!(!rule.contains(char::is_whitespace), "rule must be a token");
}

#[test]
fn ls_records_one_allow_verdict_line_and_rm_rf_root_one_deny_on_the_same_harness() {
    let tmp = tempfile::tempdir().unwrap();
    // Control: same harness, a Deny input DOES record a verdict line.
    let control = run(tmp.path(), &tmp.path().join("usage"), "rm -rf /");
    assert_eq!(
        control.iter().filter(|v| v["outcome"] == "deny").count(),
        1,
        "control: deny must be recorded in this harness: {control:?}"
    );
    // Allow input into a fresh usage dir: exactly one allow verdict line
    // (spec harness-dodc3 R2: allow is recorded) and no deny/ask line.
    let lines = run(tmp.path(), &tmp.path().join("usage2"), "ls");
    let verdicts: Vec<_> = lines
        .iter()
        .filter(|v| {
            matches!(
                v["outcome"].as_str(),
                Some("allow" | "deny" | "ask" | "block")
            )
        })
        .collect();
    assert_eq!(verdicts.len(), 1, "allow: one verdict line: {lines:?}");
    assert_eq!(verdicts[0]["outcome"], "allow", "{lines:?}");
}
