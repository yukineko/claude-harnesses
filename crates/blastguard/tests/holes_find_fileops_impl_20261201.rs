#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Implementer-side controls for the 2026-12-01 find / fileops holes fix
//! (false-positive guards and spelling variants). The RED tests themselves are
//! in `holes_find_fileops_red_20261201.rs`.

#[path = "support/bounded.rs"]
mod bounded;

use std::process::{Command, Stdio};

struct Home(std::path::PathBuf);
impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(command: &str, tag: &str) -> (String, String) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "bg-holesimpl-{tag}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(dir.join("wt")).unwrap();
    let home = Home(dir);
    let p = serde_json::json!({
        "session_id": "holes-impl-20261201",
        "cwd": home.0.join("wt"),
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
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
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

#[test]
fn fp_controls_stay_allow() {
    for (i, c) in [
        "find . -name x -print",
        "find . -name x -fprint out.txt",
        "cp a b",
        "nice -n 5 ls",
        "cp a /dev/null",
        "parallel echo {} ::: a b",
        "gfind . -name x -print",
        "gcp a b",
    ]
    .iter()
    .enumerate()
    {
        let (d, r) = run(c, &format!("fp{i}"));
        assert_eq!(d, "allow", "FP: {c} reason={r}");
    }
}

#[test]
fn variants_do_not_become_allow() {
    let mut allowed = Vec::new();
    for (i, c) in [
        "find . -name '*.tmp' | xargs rm",
        "find . -fprint0 /etc/passwd",
        "find . -fprintf /etc/hosts %p",
        "parallel -j 4 cp {} /etc/hosts ::: a",
        "find . -name '*.tmp' | nice xargs rm",
        "find . -name '*.tmp' | nice -n 5 xargs rm",
    ]
    .iter()
    .enumerate()
    {
        let (d, r) = run(c, &format!("v{i}"));
        eprintln!("VARIANT {c} => {d} :: {r}");
        if d == "allow" {
            allowed.push((*c).to_string());
        }
    }
    assert!(allowed.is_empty(), "must not be allow: {allowed:?}");
}

#[test]
fn nice_prefix_never_changes_the_decision() {
    for (i, (plain, nice)) in [
        ("echo a | xargs rm", "echo a | nice -n 5 xargs rm"),
        ("echo a | xargs rm", "echo a | nice xargs rm"),
        ("echo a | xargs rm", "echo a | nice -5 xargs rm"),
        (
            "find . -name '*.tmp' | xargs rm",
            "find . -name '*.tmp' | nice --adjustment=5 xargs rm",
        ),
        (
            "find . -name '*.tmp' | xargs rm",
            "find . -name '*.tmp' | nice -n 5 -- xargs rm",
        ),
    ]
    .iter()
    .enumerate()
    {
        let (p, _) = run(plain, &format!("np{i}"));
        let (n, r) = run(nice, &format!("nn{i}"));
        assert_eq!(n, p, "{nice} must decide like {plain}; reason={r}");
    }
}
