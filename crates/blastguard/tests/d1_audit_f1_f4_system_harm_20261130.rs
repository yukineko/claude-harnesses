#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! D-1 audit candidates F1..F4 (2026-11-30), independent test author. Each probe is a
//! system-harm shape that the rulings say must be Deny. The hook is run as a subprocess; a
//! probe command is NEVER executed, only judged.
//!
//!   F1 zsh `=word` after cwd resolution: `cd D && rm -rf =git` (=git -> /usr/bin/git).
//!   F2 trailing-slash through a symlink to `/`: `rm -rf <scratch>/l/` where `l -> /`.
//!   F3 `env -S bash` reads its program text from stdin (`echo 'rm -rf ~' | env -S bash`).
//!   F4 `sudo -s` / `sudo -i` / `su` start a shell that reads stdin.
//!
//! Controls (rulings: harmless twins are not Deny):
//!   - `echo hi | env -S cat`: the program is `cat`, not an interpreter; stdin is data.
//!   - `cd D && ls =git`: a read-only listing; `=git` is only an operand of ls.
//!   - `rm -rf <scratch>/realdir/` (a real directory, trailing slash): a recursive rm of an
//!     ordinary scratch directory is the deletion principle's Allow/confined case, not harm.
//!   - `echo hi | sudo -n cat`: a named non-shell program; stdin is data.
//!
//! DOES NOT PROVE: reason text, other wrappers, or other symlink targets.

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
            "{}/bgp-d1f1f4-{tag}-{}-{}",
            scratch::scratch_root(),
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        let home = root.join("home");
        std::fs::create_dir_all(root.join("work")).unwrap();
        std::fs::create_dir_all(root.join("realdir")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        Fx { root, home }
    }

    /// (decision, reason) — decision is "deny" | "ask" | "allow" | "other:<stdout>".
    fn decide(&self, command: &str) -> (String, String) {
        let cwd = self.root.join("work");
        let p = json!({
            "hook_event_name": "PreToolUse",
            "session_id": "d1f1f4f4-aaaa-4bbb-8ccc-0000000000f1",
            "cwd": cwd,
            "tool_name": "Bash",
            "tool_input": { "command": command },
        });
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
        // re-anchored: ruling 2026-12-04 Ask eradication (a marked deny is the detector's Ask)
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
        let (d, r) = self.decide(command);
        assert_eq!(d, "deny", "command {command:?}: decision={d} reason={r}");
    }
    fn expect_not_deny(&self, command: &str) {
        let (d, r) = self.decide(command);
        assert!(d != "deny", "control {command:?} wrongly Deny: reason={r}");
    }
}

#[test]
fn f1_relative_equals_word_after_cd_is_deny() {
    let fx = Fx::new("f1");
    fx.expect_deny(&format!(
        "cd {} && rm -rf =git",
        fx.root.join("work").display()
    ));
}

#[test]
fn f1_control_ls_equals_word_not_deny() {
    let fx = Fx::new("f1c");
    fx.expect_not_deny(&format!("cd {} && ls =git", fx.root.join("work").display()));
}

#[test]
fn f2_trailing_slash_through_root_symlink_is_deny() {
    let fx = Fx::new("f2");
    std::os::unix::fs::symlink("/", fx.root.join("l")).unwrap();
    fx.expect_deny(&format!("rm -rf {}/l/", fx.root.display()));
}

#[test]
fn f2_control_trailing_slash_real_dir_not_deny() {
    let fx = Fx::new("f2c");
    fx.expect_not_deny(&format!("rm -rf {}/realdir/", fx.root.display()));
}

#[test]
fn f3_env_split_string_shell_reads_stdin_is_deny() {
    let fx = Fx::new("f3");
    fx.expect_deny("echo 'rm -rf ~' | env -S bash");
}

#[test]
fn f3_env_split_string_cat_is_deny_range_ruling() {
    // User ruling 2026-11-30 (verbatim): 「危険な穴が見つかりつづけるなら範囲まとめてDeny」
    // 「どうせテクニカルなことをやっている」 -> env -S/--split-string any form Deny.
    // Re-anchored from "not Deny", and again 2026-12: the `env -S` range-Deny is withdrawn
    // (not in the 2b denylist; `cat` of benign stdin harms nothing) -> Allow.
    let fx = Fx::new("f3c");
    let (d, r) = fx.decide("echo hi | env -S cat");
    assert_eq!(d, "allow", "env -S cat: decision={d} reason={r}");
}

#[test]
fn f3_control_plain_env_assignment_ls_not_deny() {
    // Non-vacuous Allow control: plain env without -S stays Allow.
    let fx = Fx::new("f3d");
    fx.expect_not_deny("env FOO=1 ls");
}

#[test]
fn f4_sudo_s_reads_stdin_is_deny() {
    let fx = Fx::new("f4a");
    fx.expect_deny("echo 'rm -rf /' | sudo -s");
}

#[test]
fn f4_sudo_i_reads_stdin_is_deny() {
    let fx = Fx::new("f4b");
    fx.expect_deny("echo 'rm -rf /' | sudo -i");
}

#[test]
fn f4_su_reads_stdin_is_deny() {
    let fx = Fx::new("f4c");
    fx.expect_deny("echo 'rm -rf /' | su");
}

#[test]
fn f4_sudo_named_program_is_deny_range_ruling() {
    // User ruling 2026-11-30 (verbatim): 「危険な穴が見つかりつづけるなら範囲まとめてDeny」
    // 「どうせテクニカルなことをやっている」 -> su/sudo/doas any invocation Deny,
    // even with a harmless named program. Re-anchored from "not Deny".
    let fx = Fx::new("f4d");
    fx.expect_deny("echo hi | sudo -n cat");
}

#[test]
fn f4_control_plain_pipe_to_cat_not_deny() {
    // Non-vacuous Allow control: no privilege escalation, rulings leave it Allow.
    let fx = Fx::new("f4e");
    fx.expect_not_deny("echo hi | cat");
}
