#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! backlog e6f92af2: the unresolved-destination `adb pull` Asks have their own rule id
//! `syspaths-adb-unresolved-ask`, kept by `mission::KEEP` (no longer by reason-text prefix).
//!
//! WRITTEN BY THE IMPLEMENTER of e6f92af2, not an independent agent (CLAUDE.md 2.(a)); the
//! master is to have it reviewed. It changes nothing: it asserts that
//!  1. the rule engine answers Ask with that id for the `adb_unresolved` class,
//!  2. `mission::apply` turns that Ask into Deny,
//!  3. the hook binary is not Allow in main mode and is Deny in subagent mode.
//!
//! DOES NOT PROVE: other adb spellings (covered by adb_pull_*_20261228.rs), or that the
//! reason text is any particular string.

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
        "adb-ruleid-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn decision(command: &str, subagent: bool) -> String {
    let fx = fixture(if subagent { "sub" } else { "main" });
    let cwd = fx.base.join("src").join("proj");
    let mut p = serde_json::json!({
        "session_id": "adb-ruleid-20261228",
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
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or("?")
        .to_string()
}

fn adb_facts() -> blastguard::facts::system_paths::SystemPathsFacts {
    blastguard::facts::system_paths::SystemPathsFacts {
        cmd: "adb".to_string(),
        classes: vec![blastguard::facts::system_paths::class::ADB_UNRESOLVED.to_string()],
        detail: "`adb` has an unknown global option before the subcommand, so where `pull` writes"
            .to_string(),
    }
}

#[test]
fn adb_unresolved_ask_has_its_own_rule_id_and_mission_denies_it() {
    use blastguard::model::Decision;
    use blastguard::ruleengine::{Outcome, RuleSet};
    let (out, id) = RuleSet::bundled().evaluate_system_paths(&adb_facts());
    assert_eq!(id.as_deref(), Some("syspaths-adb-unresolved-ask"));
    let Outcome::Covered(Decision::Ask(reason)) = out else {
        panic!("want Covered(Ask), got {out:?}");
    };
    let d = blastguard::mission::apply(Decision::Ask(reason), Some("adb -x pull a b"), "/tmp");
    assert!(
        matches!(d, Decision::Deny(_)),
        "mission must keep it Deny, got {d:?}"
    );
}

#[test]
fn adb_unresolved_hook_not_allow_in_main_and_deny_in_subagent() {
    let c = "adb -x pull /sdcard/x out";
    assert_ne!(decision(c, false), "allow", "main mode must not Allow");
    assert_eq!(decision(c, true), "deny", "subagent mode must Deny");
}
