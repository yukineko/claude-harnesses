//! NOTE (review R87): the deny cases here are kept as deny regressions. The `=word`
//! allow carve-out they once guarded (backlog 19d77004) was abolished per user ruling
//! 2026-12-28. Allow assertions below are only for shapes allowed without any carve-out.
//! Backlog 19d77004 (false positive): a `>` / `>=` inside a quoted
//! interpreter argument is not a redirect.
//!
//! STATUS: the piped `python3 -c "...>=383..." | cat` shapes stay Deny (the
//! `=word` allow carve-out was abolished, user ruling 2026-12-28; see
//! docs/rulings-blastguard.md 2026-11-17 / 2026-12-12). Only the cases that
//! were allowed without a carve-out remain below.
//!
//! ROOT CAUSE (observed by probing the real hook binary):
//! `redirect /usr/bin/383` is not a PATH lookup of a bare word in the command.
//! (1) `redirect_target_candidates_one` (detect/redirect.rs, "zsh equals
//! expansion") rewrites a redirect target spelled `=word` to the stand-in
//! `/usr/bin/word`, a system directory. So `>=383` is read as `>` with target
//! `=383`, which becomes `/usr/bin/383`.
//! (2) The `>=383` is not found by the quote-aware `redirect_targets` on the
//! shell line; it comes from the interpreter PROGRAM-TEXT re-scan (detect.rs,
//! the `ProgramTextSink` / `program_is_python` pass: the Python source of
//! `python3 -c "..."` is re-scanned as shell, where its quotes are gone). Only
//! a `>` followed by `=` matters: `a>b`, `a>383`, `a >= 383` stay allowed
//! because their pseudo-target is not `=word`.
//! (3) Probe: `python3 -c "print(a>=383)"` alone is allowed; the same followed by
//! `| cat` (or `| cut ...`, `2>&1 | cat`) is denied; `echo 1 | python3 -c ...`
//! is allowed. Why the pipe changes the pass was not traced.
//! `awk "{ if (\$1>=5) print }"` and `perl -e "print 1 if 2>1"` are already
//! allowed at HEAD (they pass here as regression guards, not RED).
//!
//! DOES NOT PROVE: other interpreters (ruby, node), `>=` without `=word`
//! shape, or the unpiped python case beyond the probe above.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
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
            .join("fp_quoted_gt_19d77004_20261225")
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

// Backlog 19d77004 (false positive). The per-shape `=word` allow carve-out
// was abolished per user ruling 2026-12-28; the piped `>=word` cases that
// asserted it (reported command, ternary/cut/2>&1 pipes) were deleted. What
// remains are the shapes that were already allowed without any carve-out.
allow!(
    allow_python_c_ge_ternary,
    r#"python3 -c "print(1 if 2>=1 else 0)""#
);
allow!(
    allow_python_c_gt_comprehension,
    r#"python3 -c "x=[i for i in range(9) if i>3]""#
);
allow!(
    allow_awk_ge_in_program,
    r#"awk "{ if (\$1>=5) print }" f.txt"#
);
allow!(allow_perl_e_gt_in_program, r#"perl -e "print 1 if 2>1""#);

// Controls: a real redirect into a system dir stays denied.
deny!(deny_real_redirect_usr_bin, "echo x >/usr/bin/383");
deny!(
    deny_python_c_then_real_redirect_usr_bin,
    r#"python3 -c "print(1)" >/usr/bin/383"#
);
deny!(deny_real_append_etc_hosts, "echo x >>/etc/hosts");
