#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (observed 2026-12-07, blastguard at repo rev fdb5909ba).
//!
//! Observation: when a SUBAGENT's Bash hits a blastguard Ask, `harden_for_subagent`
//! turns it into a Deny whose reason says "Stop and report the reason below
//! verbatim to your parent agent so a human can decide", and a `queued` entry is
//! written to the relay queue (`BLASTGUARD_RELAY_DIR`, default
//! `~/.blastguard/relay/<session>.jsonl`). A human then has to process every one.
//! Two live examples needed no human judgment — both pass once rewritten literally:
//!
//! 1. `cd <dir> && /home/<user>/.cargo/bin/cargo test -p specguard --test x` ->
//!    "direct execution of the program file `.../.cargo/bin/cargo`, whose text is not
//!    in the command — blastguard cannot judge what it would do (Table B.5:
//!    Undetermined)". The bare `cargo test ...` is allowed. Two subagents issued the
//!    same command and two relays were queued.
//! 2. `cat > /tmp/.../ed.py <<'EOF' ...python that rewrites a .rs file... EOF` ->
//!    rejected. The Edit tool makes the same edit.
//!
//! User ruling (verbatim): 「でるのであれば、その理由でDenyにし、出しなおせばいいのに
//! 何度も対処させないでほしいが。」
//!
//! Expected (this file): for such rewritable cases the subagent gets a plain Deny that
//! tells it how to re-issue (bare name / Edit tool), with NO relay `queued` row and
//! NO "so a human can decide" wording.
//!
//! Case A / B are RED (ignored). The control (main session, no agent_id) records the
//! behavior observed today so the fixture is shown not to be vacuous.

#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Out {
    decision: String,
    reason: String,
    relay: String,
}

struct Fixture {
    base: PathBuf,
    repo: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let base = neutral_base::neutral_base()
            .join("backlog_20261207_rewritable_deny")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("src/repo");
        std::fs::create_dir_all(base.join("home")).unwrap();
        std::fs::create_dir_all(base.join("bin")).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let st = Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo)
            .status()
            .unwrap();
        assert!(st.success());
        Fixture { base, repo }
    }

    /// Executable `tool` in `<base>/bin`, which `run` puts first on PATH.
    fn make_tool(&self) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = self.base.join("bin/tool");
        std::fs::write(&p, "#!/bin/sh\necho tool 1.0\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn run(&self, command: &str, subagent: bool) -> Out {
        let session = format!("rw-deny-{}-{}", std::process::id(), subagent);
        let mut payload = serde_json::json!({
            "session_id": session,
            "hook_event_name": "PreToolUse",
            "cwd": self.repo.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        });
        if subagent {
            payload["agent_id"] = serde_json::json!("agent-rw-sub");
            payload["agent_type"] = serde_json::json!("general-purpose");
        }
        let relay_dir = self.base.join("relay");
        let path = format!(
            "{}:{}",
            self.base.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        git_env::scrub(&mut cmd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", &self.repo)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("BLASTGUARD_RELAY_DIR", &relay_dir)
            .env("HOME", self.base.join("home"))
            .env("PATH", path)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_SESSION_ID", &session)
            .env_remove("BLASTGUARD_ASK")
            .env_remove("TMPDIR")
            .current_dir(&self.base);
        let out = bounded::run_bounded(
            &mut cmd,
            payload.to_string().as_bytes(),
            bounded::HOOK_DEADLINE,
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let (decision, reason) = if stdout.trim().is_empty() {
            ("allow".to_string(), String::new())
        } else {
            let v: serde_json::Value = serde_json::from_str(stdout.trim())
                .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {stdout}"));
            (
                v.pointer("/hookSpecificOutput/permissionDecision")
                    .and_then(|x| x.as_str())
                    .unwrap_or_else(|| panic!("no permissionDecision in {stdout}"))
                    .to_string(),
                v.pointer("/hookSpecificOutput/permissionDecisionReason")
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
            )
        };
        Out {
            decision,
            reason,
            relay: read_all(&relay_dir),
        }
    }
}

fn read_all(dir: &Path) -> String {
    let mut s = String::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            if let Ok(t) = std::fs::read_to_string(e.path()) {
                s.push_str(&t);
            }
        }
    }
    s
}

fn case_b_command(dir: &Path) -> String {
    format!(
        "cat > {d}/ed.py <<'EOF'\n\
         import re\n\
         p = '{d}/src/lib.rs'\n\
         s = open(p).read()\n\
         s = s.replace('fn old()', 'fn new()')\n\
         open(p, 'w').write(s)\n\
         EOF\n\
         python3 {d}/ed.py",
        d = dir.display()
    )
}

#[test]
#[ignore = "RED(116fcf48): subagent rewritable deny is relayed to a human"]
fn a_subagent_absolute_path_program_is_denied_with_rewrite_hint_and_no_relay() {
    let f = Fixture::new("a");
    let tool = f.make_tool();
    let o = f.run(&format!("{} --version", tool.display()), true);
    assert_eq!(o.decision, "deny", "reason: {}", o.reason);
    assert!(
        // The backticked bare name; the generic "rewrite literally" text and the
        // backticked absolute path (`/.../tool`) do not contain this.
        o.reason.contains("`tool`"),
        "reason must tell the subagent to re-issue with the bare name `tool`: {}",
        o.reason
    );
    assert!(
        !o.relay.contains("queued"),
        "no relay `queued` row may be written for a rewritable deny: {}",
        o.relay
    );
    assert!(
        !o.reason.contains("so a human can decide"),
        "a rewritable deny must not ask the subagent to hand it to a human: {}",
        o.reason
    );
}

#[test]
#[ignore = "RED(116fcf48): subagent rewritable deny is relayed to a human"]
fn b_subagent_python_heredoc_source_rewrite_is_denied_with_edit_hint_and_no_relay() {
    let f = Fixture::new("b");
    let o = f.run(&case_b_command(&f.repo), true);
    assert_eq!(o.decision, "deny", "reason: {}", o.reason);
    assert!(
        o.reason.contains("Edit tool") && !o.reason.contains("so a human can decide"),
        "reason must tell the subagent to use the Edit tool and not hand it to a human: {}",
        o.reason
    );
    assert!(
        !o.relay.contains("queued"),
        "no relay `queued` row may be written for a rewritable deny: {}",
        o.relay
    );
}

/// Case C (observed 2026-12-07): `python3 -m pytest -p no:cacheprovider scripts/x.py -q`
/// in a subagent was denied with "`python3`: python -m runs a module — blastguard
/// cannot judge what it would do (Table B.5: Undetermined)"; 3 relays were queued for
/// the same command. The bare `pytest ...` is allowed (confirmed in main).
#[test]
#[ignore = "RED(116fcf48): subagent rewritable deny is relayed to a human"]
fn c_subagent_python_m_pytest_is_denied_with_bare_pytest_hint_and_no_relay() {
    let f = Fixture::new("c");
    {
        use std::os::unix::fs::PermissionsExt;
        let p = f.base.join("bin/pytest");
        std::fs::write(&p, "#!/bin/sh\necho pytest ok\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let o = f.run(
        "python3 -m pytest -p no:cacheprovider scripts/x.py -q",
        true,
    );
    assert_eq!(o.decision, "deny", "reason: {}", o.reason);
    assert!(
        o.reason.contains("`pytest`"),
        "reason must tell the subagent to re-issue as bare `pytest ...`: {}",
        o.reason
    );
    assert!(
        !o.relay.contains("queued"),
        "no relay `queued` row may be written for a rewritable deny: {}",
        o.relay
    );
}

/// Control: the same fixture from the main session (no agent_id). Observed
/// behavior is filled in after running (see assertion below).
#[test]
fn control_main_session_case_a() {
    let f = Fixture::new("ctl");
    let tool = f.make_tool();
    let o = f.run(&format!("{} --version", tool.display()), false);
    assert_eq!(
        (o.decision.as_str(), o.relay.as_str()),
        ("deny", ""),
        "reason: {}",
        o.reason
    );
    // Observed 2026-12-07: main gets the Table B.5 deny (marked former Ask) and
    // nothing is queued, so the fixture does trigger the rule the subagent hits.
    assert!(
        o.reason.contains("whose text is not in the command"),
        "reason: {}",
        o.reason
    );
}
