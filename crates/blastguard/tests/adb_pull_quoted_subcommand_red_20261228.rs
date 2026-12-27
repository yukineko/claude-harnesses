#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-28), backlog e3f33fe0 (independent verifier finding F1).
//!
//! `detect::system_paths::adb_pull_dest` returns `UnknownOption` (Deny) for an
//! unknown global option only when some word could still be the `pull`
//! subcommand. "Could be pull" is decided from the RAW word text: the literal
//! `pull`, or a word containing one of `$ ` * ? [ {`. Quoted or escaped
//! spellings of `pull` (`"pull"`, `p\ull`, `'pu'll`, `pu""ll`, `pu''ll`,
//! `$'pull'`) are none of those, so the command classified as "not a pull" and
//! was Allow, although the shell runs `adb pull` and writes the host path
//! (`/etc/hosts`). Undetermined is not clean (CLAUDE.md section 3): these must
//! be Deny, in main and in subagent mode.
//!
//! Controls (Allow): an unknown option with no word that can spell `pull`
//! (`adb -rf ~`, `adb -x foo`, `adb -rf /etc`) is not a pull (user ruling
//! 2026-12-05: non-pull adb is always Allow).
//!
//! DOES NOT PROVE: other host-writing adb subcommands, other spellings of
//! `pull` (ANSI-C escapes beyond `$'pull'`, brace/glob forms, which are covered
//! by other rules), cwd-relative destinations, or that the Deny reason text is
//! any particular string. Only the decision per command and mode is checked.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "adb-quoted-red-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn decision(command: &str, subagent: bool) -> (String, String) {
    let fx = fixture(if subagent { "sub" } else { "main" });
    let cwd = fx.base.join("src").join("proj");
    let mut p = serde_json::json!({
        "session_id": "adb-quoted-red-20261228",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    if subagent {
        p["agent_id"] = serde_json::json!("test-subagent");
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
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

/// Every command must have decision `want` in BOTH modes; each case printed.
fn assert_all(want: &str, commands: &[String]) {
    let mut failures = Vec::new();
    for c in commands {
        for subagent in [false, true] {
            let (d, r) = decision(c, subagent);
            println!("{c:?} subagent={subagent} => {d} ({r})");
            if d != want {
                failures.push(format!("{c:?} subagent={subagent}: want {want}, got {d}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

fn quoted_pull_commands() -> Vec<String> {
    let spellings = [
        "\"pull\"",
        "p\\ull",
        "'pu'll",
        "pu\"\"ll",
        "pu''ll",
        "$'pull'",
        "pul\\\nl",
    ];
    let mut out = Vec::new();
    for opt in ["-d", "-x"] {
        for s in spellings {
            out.push(format!("adb {opt} {s} /sdcard/x /etc/hosts"));
        }
    }
    out
}

#[test]
fn quoted_or_escaped_pull_after_unknown_option_is_deny() {
    assert_all("deny", &quoted_pull_commands());
}

#[test]
fn no_pull_capable_word_after_unknown_option_stays_allow() {
    let ctl: Vec<String> = ["adb -rf ~", "adb -x foo", "adb -rf /etc"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_all("allow", &ctl);
}
