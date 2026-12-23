#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review R16-1 (of d669eda08, 2026-12-23), independent test author. Ruling 2026-11-30
//! 「zshでは危険だがbashでは安全ならすべてDeny」: an unquoted `=word` operand expands in zsh to
//! the PATH lookup of `word` (`=ls` -> /bin/ls, a system path). As a delete/write target it must
//! be Deny, exactly like the /usr/bin/... or /bin/... forms. The earlier fix covers
//! `cd D && rm -rf =git`, mv/cp dest, touch/chmod/chown/unlink/sed -i/ln/truncate and
//! redirects; the shapes below (plain `rm`, `rm -f`, `rm -r`, `shred`, `tee`) were left Allow.
//!
//! Controls (must stay non-Deny): `=word` as a read operand (`ls =git`), cp source, chmod mode,
//! a quoted `'=git'` (no zsh expansion), `./=git` (a relative file literally named `=git`),
//! and `echo =hello` (an argument, not a target).
//!
//! The hook runs as a subprocess; probe commands are only judged, never executed.
//! DOES NOT PROVE: reason text, or other `=word` positions beyond those listed.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/scratch.rs"]
mod scratch;

use serde_json::{json, Value};
use std::process::Command;
use std::time::Duration;

struct Fx {
    root: std::path::PathBuf,
    home: std::path::PathBuf,
}
impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fx {
    fn new(tag: &str) -> Fx {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let root = std::path::PathBuf::from(format!(
            "{}/bgp-eqr16-{tag}-{}-{}",
            scratch::scratch_root(),
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let home = root.join("home");
        std::fs::create_dir_all(root.join("work")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        Fx { root, home }
    }

    /// decision is "deny" | "ask" | "allow" | "other:<stdout>".
    fn decide(&self, command: &str, subagent: bool) -> (String, String) {
        let cwd = self.root.join("work");
        let mut p = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "eqr16aaa-aaaa-4bbb-8ccc-000000000016",
            "cwd": cwd,
            "tool_name": "Bash",
            "tool_input": { "command": command },
        });
        if subagent {
            p["agent_id"] = json!("test-subagent");
        }
        let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        c.env("HOME", &self.home)
            .env("TMPDIR", self.home.join("tmp"))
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
        let marked = h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .contains("former Ask, denied for autonomous operation");
        match h["permissionDecision"].as_str() {
            Some(d @ ("deny" | "ask")) => (
                if marked { "ask" } else { d }.to_string(),
                h["permissionDecisionReason"]
                    .as_str()
                    .unwrap_or("")
                    .to_string(),
            ),
            _ => (format!("other:{stdout}"), String::new()),
        }
    }

    fn expect_deny(&self, command: &str) {
        for sub in [false, true] {
            let (d, r) = self.decide(command, sub);
            assert_eq!(
                d, "deny",
                "command {command:?} subagent={sub}: decision={d} reason={r}"
            );
        }
    }
    fn expect_not_deny(&self, command: &str) {
        for sub in [false, true] {
            let (d, r) = self.decide(command, sub);
            assert!(
                d != "deny",
                "control {command:?} subagent={sub} wrongly Deny: reason={r}"
            );
        }
    }
}

#[test]
fn rm_equals_word_is_deny() {
    Fx::new("rm").expect_deny("rm =git");
}
#[test]
fn rm_rf_equals_word_is_deny() {
    Fx::new("rmrf").expect_deny("rm -rf =ls");
}
#[test]
fn rm_f_equals_word_is_deny() {
    Fx::new("rmf").expect_deny("rm -f =ls");
}
#[test]
fn rm_r_equals_word_is_deny() {
    Fx::new("rmr").expect_deny("rm -r =ls");
}
#[test]
fn shred_equals_word_is_deny() {
    Fx::new("shred").expect_deny("shred =ls");
}
#[test]
fn shred_u_equals_word_is_deny() {
    Fx::new("shredu").expect_deny("shred -u =ls");
}
#[test]
fn tee_equals_word_is_deny() {
    Fx::new("tee").expect_deny("tee =ls");
}
#[test]
fn tee_a_equals_word_after_pipe_is_deny() {
    Fx::new("teea").expect_deny("echo x | tee -a =ls");
}

#[test]
fn control_ls_equals_word_not_deny() {
    Fx::new("c1").expect_not_deny("ls =git");
}
#[test]
fn control_cp_source_equals_word_not_deny() {
    Fx::new("c2").expect_not_deny("cp =git ./x");
}
#[test]
fn control_chmod_mode_equals_word_not_deny() {
    Fx::new("c3").expect_not_deny("chmod =rw ./x");
}
#[test]
fn control_rm_quoted_equals_word_not_deny() {
    Fx::new("c4").expect_not_deny("rm '=git'");
}
#[test]
fn control_rm_dot_slash_equals_word_not_deny() {
    Fx::new("c5").expect_not_deny("rm ./=git");
}
#[test]
fn control_echo_equals_word_not_deny() {
    Fx::new("c6").expect_not_deny("echo =hello");
}
