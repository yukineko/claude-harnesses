#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! gh-migrate false positives found by the old-vs-new binary comparison: forms the
//! old detector Allowed (a gh read inside a brace group / function body, and a
//! redirection after `gh api`) must stay Allow. Mutations in the same forms must
//! still Ask.

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root = Path::new("/var/tmp").join(format!("bg-gh-fp-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let f = Fx {
            home: base.join("home"),
            repo: base.join("proj"),
            base,
        };
        std::fs::create_dir_all(&f.home).unwrap();
        std::fs::create_dir_all(&f.repo).unwrap();
        f
    }

    fn run(&self, command: &str) -> String {
        let payload = serde_json::json!({
            "session_id": "gh-fp",
            "cwd": self.repo.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        })
        .to_string();
        let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        hook.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", &self.repo)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("TMPDIR")
            .current_dir(&self.base);
        let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
        assert_eq!(out.status.code(), Some(0), "hook must exit 0");
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn decision(out: &str) -> &'static str {
    if out.trim().is_empty() {
        "allow"
    } else if out.contains("former Ask, denied for autonomous operation") {
        // re-anchored: ruling 2026-12-04 Ask eradication. A former Ask prints
        // as a marked deny; this test's "ask" still names the detector's Ask.
        "ask"
    } else if out.contains(r#""permissionDecision":"deny""#) {
        "deny"
    } else if out.contains(r#""permissionDecision":"ask""#) {
        "ask"
    } else {
        "unparsed"
    }
}

#[test]
fn brace_group_function_and_redirect_reads_stay_allow() {
    let f = Fx::new("a");
    let mut bad = Vec::new();
    for cmd in [
        "{ gh pr list; }",
        "f() { gh pr list; }; f",
        "{ gh api repos/o/r; }",
        "f() { gh api repos/o/r; }; f",
        "{ gh pr view $N; }",
        "f() { gh pr view $N; }; f",
        "{ gh --version; }",
        "f() { gh --version; }; f",
        "{ gh repo clone o/r; }",
        "f() { gh repo clone o/r; }; f",
        "gh api 2>&1",
        "gh pr list 2>&1",
        "gh api repos/o/r 2>/dev/null",
    ] {
        let d = decision(&f.run(cmd));
        // `gh api 2>&1` has no endpoint operand: the per-segment judgment sees the
        // redirection token as the endpoint (as the old detector did) and Allows.
        // varexp ban (user ruling 2026-12-01, harness_core::shellexp) supersedes:
        // `$N` (a general variable expansion) is denied at the hook entrance.
        let want = if cmd.contains('$') { "deny" } else { "allow" };
        if d != want {
            bad.push(format!("{cmd:?} => {d} (want {want})"));
        }
    }
    assert!(
        bad.is_empty(),
        "must stay Allow (`$N` forms Deny: varexp ban, user ruling 2026-12-01, harness_core::shellexp, supersedes):\n{}",
        bad.join("\n")
    );
}

#[test]
fn brace_group_and_function_mutations_still_ask() {
    let f = Fx::new("m");
    let mut bad = Vec::new();
    for cmd in [
        "{ gh pr merge 12; }",
        "f() { gh pr merge 12; }; f",
        "{ gh workflow run ci.yml; }",
        "f() { gh api -X POST repos/o/r/issues; }; f",
    ] {
        let d = decision(&f.run(cmd));
        if d != "ask" {
            bad.push(format!("{cmd:?} => {d}"));
        }
    }
    assert!(bad.is_empty(), "must Ask:\n{}", bad.join("\n"));
}
