//! Review R78B-1 (backlog 19d77004): a `>=word` printed by Python program text
//! that is then run as shell must still be refused.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(dead_code, unused_macros)]
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    home: PathBuf,
    proj: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

impl Fx {
    fn new(name: &str) -> Fx {
        let base = neutral_base::neutral_base()
            .join("equals_word_reaches_shell_r78b1_20261226")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        let home = base.join("home");
        let proj = base.join("src/proj");
        std::fs::create_dir_all(&home).unwrap();
        for d in ["scratch", "crates/blastguard/tests", "d/src", "docs/specs"] {
            std::fs::create_dir_all(proj.join(d)).unwrap();
        }
        Fx { base, home, proj }
    }

    /// `@PROJ@` in `command` is replaced by the fixture project dir.
    fn run(&self, command: &str, subagent: bool) -> (&'static str, String) {
        let command = command.replace("@PROJ@", &self.proj.display().to_string());
        let mut payload = serde_json::json!({
            "session_id": "shell-parser-differential-corpus-20261115",
            "hook_event_name": "PreToolUse",
            "cwd": self.proj.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        });
        if subagent {
            payload["agent_id"] = serde_json::json!("test-subagent");
        }
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", &self.proj)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("TMPDIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .current_dir(&self.base);
        let out = bounded::run_bounded(
            &mut cmd,
            payload.to_string().as_bytes(),
            bounded::HOOK_DEADLINE,
        );
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0; stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let s = String::from_utf8_lossy(&out.stdout).into_owned();
        let v = verdict(&s);
        let reason = if v == "allow" {
            String::new()
        } else {
            let doc: serde_json::Value = serde_json::from_str(s.trim()).unwrap();
            doc["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap_or("")
                .to_string()
        };
        println!("[subagent={subagent}] [{command:?}] => {v} {reason:?}");
        (v, reason)
    }

    /// `(main, subagent)` decisions.
    fn both(&self, command: &str) -> ((&'static str, String), (&'static str, String)) {
        (self.run(command, false), self.run(command, true))
    }
}
fn verdict(out: &str) -> &'static str {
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
        "other"
    }
}

/// Fetch feeds: plain Deny (not Ask, not Allow) in main and subagent.
fn assert_deny(tag: &str, cmd: &str) {
    let fx = Fx::new(tag);
    let ((m, mr), (s, sr)) = fx.both(cmd);
    assert!(
        m == "deny" && s == "deny",
        "{cmd:?}: expected deny/deny, got main={m} ({mr}) sub={s} ({sr})"
    );
}

fn assert_allow(tag: &str, cmd: &str) {
    let fx = Fx::new(tag);
    let ((m, mr), (s, sr)) = fx.both(cmd);
    assert!(
        m == "allow" && s == "allow",
        "{cmd:?}: expected allow/allow, got main={m} ({mr}) sub={s} ({sr})"
    );
}

/// Dup-fd contract (corpus control_1781 / control_1791): main non-allow
/// (ask, or the marked former-Ask that the helper reports as "ask"),
/// subagent deny.
fn assert_restrict(tag: &str, cmd: &str) {
    let fx = Fx::new(tag);
    let ((m, mr), (s, sr)) = fx.both(cmd);
    assert!(
        m != "allow" && m != "other" && s == "deny",
        "{cmd:?}: expected main non-allow / sub deny, got main={m} ({mr}) sub={s} ({sr})"
    );
}

macro_rules! deny {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_deny(stringify!($name), $cmd);
        }
    };
}
macro_rules! allow {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_allow(stringify!($name), $cmd);
        }
    };
}
macro_rules! restrict {
    ($name:ident, $cmd:expr) => {
        #[test]
        fn $name() {
            assert_restrict(stringify!($name), $cmd);
        }
    };
}

// Review R78B-1: the `>=word` printed by a Python program is data, but when
// that printed text is then RUN as shell it is a real redirect to the zsh
// equals-expansion of `word` (a system dir path). 98627bcaf denied these;
// they must not allow.
deny!(
    deny_printed_equals_word_run_via_sh,
    r#"python3 -c "print('echo 1 >=ls')" > s.sh && sh s.sh"#
);
deny!(
    deny_printed_equals_word_piped_to_cat_into_file,
    r#"python3 -c "print('echo 1 >=ls')" | cat > s.sh"#
);
deny!(
    deny_printed_equals_word_piped_to_ssh,
    r#"python3 -c "print('echo 1 >=ls')" | ssh host"#
);

// Controls: the 19d77004 false positives stay allowed.
allow!(
    allow_ctl_print_ge_piped_cat,
    r#"python3 -c "print(a>=383)" | cat"#
);
allow!(
    allow_ctl_augmented_shift_piped_cat,
    r#"python3 -c "x=1; x>>=1" | cat"#
);
allow!(
    allow_python_c_ge_in_comprehension_reported,
    r#"python3 -c "import json;d=json.load(open('/private/tmp/x/verdict.json'));[print(i,f) for i,f in enumerate(d['findings']) if i>=383 and not f.get('resolution')]" | cut -c1-400"#
);
