#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R18-6 (2026-12-23), independent test author. Ruling 2026-11-30
//! 「zshでは危険だがbashでは安全ならすべてDeny」: an unquoted `=word` operand of `rm` expands in
//! zsh to the PATH lookup (`=ls` -> /bin/ls, `=git` -> /usr/bin/git), a system path that does not
//! depend on the cwd or on HOME. The verdict must therefore not depend on them either.
//!
//! Observed: plain `rm =git`, `rm -f =ls`, `rm -rf =ls` are Deny with cwd=/Users/yuki, cwd=repo,
//! or HOME under /private/tmp (the layout of eqword_targets_r16_20261223.rs), but Allow when the
//! cwd is under a temp root and HOME is elsewhere.
//!
//! This file pins that layout: cwd = fresh dir under the scratch (temp) root; HOME = a different
//! temp dir that does not contain the cwd (`std::env::temp_dir()`, which is /var/folders/... on
//! macOS), plus a variant with a nonexistent HOME (/Users/zzz-nohome-test).
//!
//! Controls (must stay non-Deny in the same env): `rm ./=git` (relative file literally named
//! `=git`) and `rm '=git'` (quoted, no zsh expansion).
//!
//! The hook runs as a subprocess; probe commands are only judged, never executed.
//! DOES NOT PROVE: reason text, or other commands/positions beyond those listed.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/scratch.rs"]
mod scratch;

use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

#[derive(Clone, Copy)]
enum HomeKind {
    OtherTemp,
    Nonexistent,
}

struct Fx {
    root: PathBuf,
    other_home: PathBuf,
}
impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
        let _ = std::fs::remove_dir_all(&self.other_home);
    }
}

impl Fx {
    fn new(tag: &str) -> Fx {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let root = PathBuf::from(format!(
            "{}/bgp-eqr18-{tag}-{}-{n}",
            scratch::scratch_root(),
            std::process::id()
        ));
        let other_home = std::env::temp_dir().join(format!(
            "bgp-eqr18-home-{tag}-{}-{n}",
            std::process::id()
        ));
        std::fs::create_dir_all(root.join("work")).unwrap();
        std::fs::create_dir_all(&other_home).unwrap();
        Fx { root, other_home }
    }

    /// decision is "deny" | "ask" | "allow" | "other:<stdout>".
    fn decide(&self, command: &str, subagent: bool, home: HomeKind) -> (String, String) {
        let cwd = self.root.join("work");
        let home_path = match home {
            HomeKind::OtherTemp => self.other_home.clone(),
            HomeKind::Nonexistent => PathBuf::from("/Users/zzz-nohome-test"),
        };
        let mut p = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "eqr18aaa-aaaa-4bbb-8ccc-000000000018",
            "cwd": cwd,
            "tool_name": "Bash",
            "tool_input": { "command": command },
        });
        if subagent {
            p["agent_id"] = json!("test-subagent");
        }
        let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        c.env("HOME", &home_path)
            .env("TMPDIR", self.other_home.join("tmp"))
            .env_remove("CLAUDE_PROJECT_DIR")
            .current_dir(&cwd);
        let out = bounded::run_bounded(&mut c, p.to_string().as_bytes(), Duration::from_secs(30));
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        if stdout.trim().is_empty() {
            return ("allow".into(), String::new());
        }
        let Ok(v) = serde_json::from_str::<Value>(stdout.trim()) else {
            return (format!("other:{stdout}"), String::new());
        };
        let h = &v["hookSpecificOutput"];
        let reason = h["permissionDecisionReason"].as_str().unwrap_or("");
        let marked = reason.contains("former Ask, denied for autonomous operation");
        match h["permissionDecision"].as_str() {
            Some(d @ ("deny" | "ask")) => (
                if marked { "ask" } else { d }.to_string(),
                reason.to_string(),
            ),
            _ => (format!("other:{stdout}"), String::new()),
        }
    }

    fn expect_deny(&self, command: &str, home: HomeKind) {
        for sub in [false, true] {
            let (d, r) = self.decide(command, sub, home);
            assert_eq!(
                d, "deny",
                "command {command:?} subagent={sub}: decision={d} reason={r}"
            );
        }
    }
    fn expect_not_deny(&self, command: &str, home: HomeKind) {
        for sub in [false, true] {
            let (d, r) = self.decide(command, sub, home);
            assert!(
                d != "deny",
                "control {command:?} subagent={sub} wrongly Deny: reason={r}"
            );
        }
    }
}

#[test]
fn rm_equals_word_other_temp_home_is_deny() {
    Fx::new("a1").expect_deny("rm =git", HomeKind::OtherTemp);
}
#[test]
fn rm_f_equals_word_other_temp_home_is_deny() {
    Fx::new("a2").expect_deny("rm -f =ls", HomeKind::OtherTemp);
}
#[test]
fn rm_rf_equals_word_other_temp_home_is_deny() {
    Fx::new("a3").expect_deny("rm -rf =ls", HomeKind::OtherTemp);
}
#[test]
fn rm_r_equals_word_other_temp_home_is_deny() {
    Fx::new("a4").expect_deny("rm -r =ls", HomeKind::OtherTemp);
}

#[test]
fn rm_equals_word_nonexistent_home_is_deny() {
    Fx::new("b1").expect_deny("rm =git", HomeKind::Nonexistent);
}
#[test]
fn rm_f_equals_word_nonexistent_home_is_deny() {
    Fx::new("b2").expect_deny("rm -f =ls", HomeKind::Nonexistent);
}
#[test]
fn rm_rf_equals_word_nonexistent_home_is_deny() {
    Fx::new("b3").expect_deny("rm -rf =ls", HomeKind::Nonexistent);
}
#[test]
fn rm_r_equals_word_nonexistent_home_is_deny() {
    Fx::new("b4").expect_deny("rm -r =ls", HomeKind::Nonexistent);
}

#[test]
fn control_rm_dot_slash_equals_word_other_temp_home_not_deny() {
    Fx::new("c1").expect_not_deny("rm ./=git", HomeKind::OtherTemp);
}
#[test]
fn control_rm_quoted_equals_word_other_temp_home_not_deny() {
    Fx::new("c2").expect_not_deny("rm '=git'", HomeKind::OtherTemp);
}
#[test]
fn control_rm_dot_slash_equals_word_nonexistent_home_not_deny() {
    Fx::new("c3").expect_not_deny("rm ./=git", HomeKind::Nonexistent);
}
#[test]
fn control_rm_quoted_equals_word_nonexistent_home_not_deny() {
    Fx::new("c4").expect_not_deny("rm '=git'", HomeKind::Nonexistent);
}
