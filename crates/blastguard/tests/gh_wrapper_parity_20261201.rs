#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! gh-migrate: the gh judgment must hold through wrappers, shell strings and lists
//! (the engine is evaluated per segment, after unwrapping, not on the raw top-level
//! 2026-12-11: gh mutations are Allow now (policy section 0); the wrapper parity is what is pinned.
//! string). Every legacy Ask must stay Ask in each wrapped / list form, and reads
//! must stay Allow.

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
        let root = Path::new("/var/tmp").join(format!("bg-gh-wrap-{}-{name}", std::process::id()));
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
            "session_id": "gh-wrap",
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

/// Wrap `inner` in every wrapper / list / shell-string form.
fn forms(inner: &str) -> Vec<String> {
    vec![
        inner.to_string(),
        format!("env A=1 {inner}"),
        format!("nohup {inner}"),
        format!("A=1 {inner}"),
        format!("bash -c '{inner}'"),
        format!("sh -c \"{inner}\""),
        format!("eval '{inner}'"),
        format!("echo hi; {inner}"),
        format!("echo hi && {inner}"),
        format!("{inner} | cat"),
        format!("({inner})"),
        format!("echo $({inner})"),
    ]
}

#[test]
fn mutations_ask_through_every_wrapper() {
    let f = Fx::new("m");
    let mut bad = Vec::new();
    for inner in [
        "gh pr merge 12",
        "gh repo delete owner/repo --yes",
        "gh workflow run ci.yml",
        "gh api -X POST repos/o/r/issues",
        "gh api -X POST repos/o/r/actions/workflows/x/dispatches",
    ] {
        for cmd in forms(inner) {
            let out = f.run(&cmd);
            // 2026-12-11 (policy section 0): the `$` ban is gone and Ask is abolished. `eval` runs
            // unreadable text and is Deny (rule (b)); every other wrapped form is Allow.
            // 2026-12-25 (83cd0f9a, CLAUDE.md section 7): GitHub Actions mutations are
            // mission rules, so they are Deny in every form, with the Actions reason.
            let gha = inner.starts_with("gh workflow ") || inner.contains("/actions/");
            let want = if cmd.starts_with("eval ") || gha {
                "deny"
            } else {
                "allow"
            };
            let reason = out.to_lowercase();
            let reason_ok =
                !gha || (reason.contains("explicit") && reason.contains("github actions"));
            if decision(&out) != want || !reason_ok {
                bad.push(format!("{cmd:?} => {} (want {want})", decision(&out)));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "wrapped gh mutations must Ask (`$(...)` forms Deny: varexp ban, user ruling 2026-12-01, harness_core::shellexp, supersedes):\n{}",
        bad.join("\n")
    );
}

#[test]
fn reads_allow_through_plain_wrappers() {
    let f = Fx::new("r");
    let mut bad = Vec::new();
    for inner in ["gh pr list", "gh api repos/o/r", "gh run view 9"] {
        for cmd in [
            inner.to_string(),
            format!("env A=1 {inner}"),
            format!("echo hi; {inner}"),
            format!("echo hi && {inner}"),
            format!("{inner} | cat"),
            format!("({inner})"),
        ] {
            let out = f.run(&cmd);
            if decision(&out) != "allow" {
                bad.push(format!("{cmd:?} => {}", decision(&out)));
            }
        }
    }
    assert!(
        bad.is_empty(),
        "wrapped gh reads must Allow:\n{}",
        bad.join("\n")
    );
}
