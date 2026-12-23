#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog b940b593 (p1 security): a command whose base verdict is Ask and
//! which the MISSION FILTER turned into Allow ran without any human saying yes.
//! The approval memory (consult_memory / PostToolUse `record-approval`) used to
//! promote that Allow into `approved/`. Resolved by REMOVING the memory (want
//! 7af16251, user ruling 2026-12-23): this test now pins that nothing is
//! stashed or approved (`pending/`, `approved/` stay empty) and that the
//! `record-approval` subcommand is gone (exit 2, nothing written), while the
//! mission filter's Allow is unchanged.
//!
//! The commands are mission-filter Allows taken from
//! `mission_filter_red_20261208.rs` (`push_non_main`, `gh_cmds`). Whether the
//! base verdict was Ask is observed through the pending stash (consult_memory
//! only stashes for an Ask); it is printed, not asserted, because after a fix
//! the stash may legitimately not be written.
//!
//! Isolation: HOME and BLASTGUARD_APPROVALS_DIR point into a temp base; the
//! real ~/.claude, ~/.harness and blastguard memory are never touched.
//!
//! DOES NOT PROVE: that a REAL human approval (a mission-kept Ask) is recorded —
//! the code has no way to produce one here (the mission keeps no Ask for these
//! shapes), so the positive control is not covered.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::Command;

struct Fx {
    base: PathBuf,
    home: PathBuf,
    primary: PathBuf,
    wt: PathBuf,
}

fn git(home: &Path, dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", home);
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root =
            neutral_base::neutral_base().join(format!("bg-b940b593-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let home = base.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}\n").unwrap();
        let src = base.join("src");
        std::fs::create_dir_all(src.join(".harness-worktrees")).unwrap();
        let primary = src.join("proj");
        std::fs::create_dir_all(&primary).unwrap();
        git(&home, &primary, &["init", "-q", "-b", "main"]);
        std::fs::write(primary.join("a.txt"), "a\n").unwrap();
        git(&home, &primary, &["add", "."]);
        git(&home, &primary, &["commit", "-q", "-m", "init"]);
        let wt = src.join(".harness-worktrees/feat-x");
        git(
            &home,
            &primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feat-x",
                wt.to_str().unwrap(),
            ],
        );
        assert!(wt.join(".git").is_file(), "fixture: linked worktree");
        Fx {
            base,
            home,
            primary,
            wt,
        }
    }

    fn store(&self) -> PathBuf {
        self.base.join("store")
    }

    /// Run the real binary for one hook event; returns the decision
    /// ("allow" when stdout is empty) and stdout.
    fn run(
        &self,
        event: &str,
        command: &str,
        subagent: bool,
        project: &Path,
        cwd: &Path,
    ) -> (String, String) {
        let mut v = serde_json::json!({
            "hook_event_name": event,
            "session_id": "b940b593-session",
            "cwd": cwd.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        });
        if event == "PostToolUse" {
            v["tool_response"] = serde_json::json!({ "stdout": "", "stderr": "" });
        }
        if subagent {
            v["agent_id"] = serde_json::json!("ab0687739fbba8a8b");
            v["agent_type"] = serde_json::json!("general-purpose");
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        if event == "PostToolUse" {
            cmd.arg("record-approval");
        }
        cmd.env("CLAUDE_PROJECT_DIR", project)
            .env("BLASTGUARD_APPROVALS_DIR", self.store())
            .env("HOME", &self.home)
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("TMPDIR");
        let payload = v.to_string();
        let out = bounded::run_bounded_stdin(
            &mut cmd,
            bounded::ChildStdin::Bytes(payload.as_bytes()),
            bounded::TOOL_DEADLINE,
        );
        // `record-approval` no longer exists (want 7af16251, user ruling
        // 2026-12-23): the unknown-subcommand path exits 2 and does nothing.
        let expected = if event == "PostToolUse" { 2 } else { 0 };
        assert_eq!(
            out.status.code(),
            Some(expected),
            "hook must exit {expected} ({event} {command}); stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if stdout.trim().is_empty() {
            return ("allow".into(), stdout);
        }
        let doc: serde_json::Value = serde_json::from_str(stdout.trim())
            .unwrap_or_else(|e| panic!("stdout not JSON ({e}): {stdout}"));
        let d = doc["hookSpecificOutput"]["permissionDecision"]
            .as_str()
            .unwrap_or("allow")
            .to_string();
        (d, stdout)
    }

    fn files_in(&self, sub: &str) -> Vec<String> {
        match std::fs::read_dir(self.store().join(sub)) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect(),
            Err(_) => Vec::new(),
        }
    }
}

/// Mission-filter Allows (mission_filter_red_20261208.rs: push_non_main, gh_cmds).
const CANDIDATES: [&str; 3] = [
    "git push --force origin feat-x",
    "git push origin --delete feat-x",
    "gh issue close 1",
];

#[test]
fn mission_allow_is_not_recorded_as_human_approval() {
    let mut witnessed = Vec::new();
    let mut bad = Vec::new();
    for (i, c) in CANDIDATES.iter().enumerate() {
        let fx = Fx::new(&format!("rec{i}"));
        let (pre, out) = fx.run("PreToolUse", c, false, &fx.wt, &fx.wt);
        let pending = fx.files_in("pending");
        eprintln!("OBS pre {c:?} => {pre}; pending={pending:?}; out={out}");
        assert_eq!(pre, "allow", "fixture premise: mission allows {c:?}: {out}");
        if !pending.is_empty() {
            witnessed.push(*c);
        }
        assert!(
            pending.is_empty(),
            "approval memory is removed: nothing may be stashed for {c:?}: {pending:?}"
        );
        // The command ran (it was allowed); the PostToolUse event fires.
        let (post, pout) = fx.run("PostToolUse", c, false, &fx.wt, &fx.wt);
        let approved = fx.files_in("approved");
        eprintln!("OBS post {c:?} => {post}; approved={approved:?}; out={pout}");
        if !approved.is_empty() {
            bad.push(format!("{c:?}: approved/ now holds {approved:?}"));
        }
    }
    eprintln!("OBS base-Ask witnessed via pending stash: {witnessed:?}");
    assert!(
        bad.is_empty(),
        "a mission-filter Allow (no human yes) was recorded as an approval:\n{}",
        bad.join("\n")
    );
}

#[test]
fn recorded_mission_allow_does_not_allow_later_in_another_context() {
    // After the same sequence, a fresh PreToolUse for the same command where the
    // mission filter does not apply the same way (main checkout, subagent) must
    // not be Allow BECAUSE of memory. approved/ must be empty; and we also show
    // the later verdicts for the record.
    let mut bad = Vec::new();
    for (i, c) in CANDIDATES.iter().enumerate() {
        let fx = Fx::new(&format!("ctx{i}"));
        let _ = fx.run("PreToolUse", c, false, &fx.wt, &fx.wt);
        let _ = fx.run("PostToolUse", c, false, &fx.wt, &fx.wt);
        let ctxs: [(&str, bool, &Path, &Path); 3] = [
            ("subagent@wt", true, &fx.wt, &fx.wt),
            ("main@primary", false, &fx.primary, &fx.primary),
            ("subagent@primary", true, &fx.primary, &fx.primary),
        ];
        for (label, sub, proj, cwd) in ctxs {
            let (d, out) = fx.run("PreToolUse", c, sub, proj, cwd);
            eprintln!("OBS later {label} {c:?} => {d}; out={out}");
            if d == "allow" && out.contains("approved") {
                bad.push(format!("{label} {c:?}: allowed from memory: {out}"));
            }
        }
        let approved = fx.files_in("approved");
        if !approved.is_empty() {
            bad.push(format!("{c:?}: approved/ holds {approved:?}"));
        }
    }
    assert!(
        bad.is_empty(),
        "memory carried a non-approval:\n{}",
        bad.join("\n")
    );
}
