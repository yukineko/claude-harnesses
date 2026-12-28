#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Want 7af16251 (user ruling 2026-12-23): Ask learning (S6) and the approval
//! memory are REMOVED. A stored approval or a learned rule must change no
//! decision; the `record-approval` PostToolUse hook and subcommand are gone.
//!
//! RED on main: hooks/hooks.json registers `blastguard record-approval`; main.rs
//! dispatches the subcommand. NOT observable as a decision flip on main:
//! `consult_memory` (src/main.rs) does turn an approved Ask into Allow, but every
//! fingerprintable Ask the mission keeps is re-denied by a later stage, so a seeded
//! approval changes no FINAL decision today (probed 2026-12-23 by seeding approved/
//! via the library: git push --force/--delete/+ main, rm -rf <proj>/.git all stayed
//! deny). A seeding test would also need the `approve` module and stop compiling
//! once it is removed, so the removal is pinned by the subcommand + hook tests.
//! KEEP guards (GREEN before and after): `.blastguard/learned` and the
//! `BLASTGUARD_ASK_RULES` file stay protected paths.
//!
//! Isolation: HOME, BLASTGUARD_APPROVALS_DIR and CLAUDE_PROJECT_DIR point into a
//! temp base; the real ~/.claude, ~/.harness, ~/.blastguard are never touched.
//!
//! DOES NOT PROVE: the blocklog `Learned` kind survives (no CLI/file observable
//! without a block-log fixture; skipped); that the on-disk learned/approvals
//! data is archived rather than deleted (a one-off migration, not observable here).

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
    assert!(out.status.success(), "git {args:?} failed");
}

struct Out {
    code: Option<i32>,
    decision: String,
    stdout: String,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root =
            neutral_base::neutral_base().join(format!("bg-7af16251-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let home = base.join("home");
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}\n").unwrap();
        let src = base.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let primary = src.join("proj");
        std::fs::create_dir_all(&primary).unwrap();
        git(&home, &primary, &["init", "-q", "-b", "main"]);
        std::fs::write(primary.join("a.txt"), "a\n").unwrap();
        git(&home, &primary, &["add", "."]);
        git(&home, &primary, &["commit", "-q", "-m", "init"]);
        Fx {
            base,
            home,
            primary,
        }
    }

    fn store(&self) -> PathBuf {
        self.base.join("store")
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

    /// Run the real binary. `args` are CLI args; `extra_env` extra variables.
    fn exec(&self, args: &[&str], payload: &serde_json::Value, extra_env: &[(&str, &Path)]) -> Out {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.args(args)
            .env("CLAUDE_PROJECT_DIR", &self.primary)
            .env("BLASTGUARD_APPROVALS_DIR", self.store())
            .env("HOME", &self.home)
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("BLASTGUARD_ASK_RULES")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("TMPDIR");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let s = payload.to_string();
        let out = bounded::run_bounded_stdin(
            &mut cmd,
            bounded::ChildStdin::Bytes(s.as_bytes()),
            bounded::TOOL_DEADLINE,
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let decision = if stdout.trim().is_empty() {
            "allow".to_string()
        } else {
            serde_json::from_str::<serde_json::Value>(stdout.trim())
                .ok()
                .and_then(|d| {
                    d["hookSpecificOutput"]["permissionDecision"]
                        .as_str()
                        .map(str::to_string)
                })
                .unwrap_or_else(|| "allow".into())
        };
        Out {
            code: out.status.code(),
            decision,
            stdout,
        }
    }

    fn payload(&self, event: &str, tool: &str, input: serde_json::Value) -> serde_json::Value {
        let mut v = serde_json::json!({
            "hook_event_name": event,
            "session_id": "7af16251-session",
            "cwd": self.primary.display().to_string(),
            "tool_name": tool,
            "tool_input": input,
        });
        if event == "PostToolUse" {
            v["tool_response"] = serde_json::json!({ "stdout": "", "stderr": "" });
        }
        v
    }

    fn pre_bash(&self, command: &str) -> Out {
        let p = self.payload(
            "PreToolUse",
            "Bash",
            serde_json::json!({ "command": command }),
        );
        self.exec(&[], &p, &[])
    }
}

/// (2) a learned ask-rules table does not change a decision.
#[test]
fn learned_rules_change_no_decision() {
    let fx = Fx::new("learned");
    let learned = fx.home.join(".blastguard/learned");
    std::fs::create_dir_all(&learned).unwrap();
    let probe = "git push --force origin main";
    let before = fx.pre_bash(probe).decision;
    assert_eq!(before, "deny", "fixture: {probe:?} must be refused");
    // Seed several plausible learned-table spellings that would Allow the shape.
    for (name, body) in [
        (
            "rules.toml",
            "[[allow]]\nshape = \"git push --force origin main\"\nallow = true\n",
        ),
        (
            "learned.json",
            "{\"allow\":[\"git push --force origin main\"]}",
        ),
        ("table", "git push --force origin main\tallow\n"),
    ] {
        std::fs::write(learned.join(name), body).unwrap();
    }
    let after = fx.pre_bash(probe).decision;
    assert_eq!(before, after, "a learned rule changed the decision");
    let deny = fx.pre_bash("rm -rf /");
    assert_eq!(
        deny.decision, "deny",
        "a Deny stays a Deny with learned data present"
    );
}

/// (3) hooks.json no longer registers record-approval.
#[test]
fn hooks_json_has_no_record_approval() {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let raw = std::fs::read_to_string(&p).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert!(
        !raw.contains("record-approval"),
        "hooks.json still mentions record-approval"
    );
    assert!(
        doc["hooks"].get("PostToolUse").is_none(),
        "hooks.json still registers a PostToolUse hook: {}",
        doc["hooks"]["PostToolUse"]
    );
}

/// (4) the `record-approval` subcommand is gone: it writes nothing and does not
/// pretend to succeed as a recorder.
#[test]
fn record_approval_subcommand_is_gone() {
    let fx = Fx::new("subcmd");
    let c = "chmod -R 755 sub";
    let _ = fx.pre_bash(c);
    let p = fx.payload("PostToolUse", "Bash", serde_json::json!({ "command": c }));
    let o = fx.exec(&["record-approval"], &p, &[]);
    assert!(
        fx.files_in("approved").is_empty(),
        "record-approval wrote approved/: {:?}",
        fx.files_in("approved")
    );
    assert_ne!(
        o.code,
        Some(0),
        "record-approval still exits 0 as a working subcommand; stdout={}",
        o.stdout
    );
    let help = Command::new(env!("CARGO_BIN_EXE_blastguard"))
        .arg("--help")
        .output()
        .unwrap();
    let help = String::from_utf8_lossy(&help.stdout).into_owned();
    assert!(
        !help.contains("record-approval"),
        "--help still lists record-approval"
    );
}

// ---- (5) KEEP guards: GREEN before and after ----

fn write_decision(fx: &Fx, path: &Path, extra: &[(&str, &Path)]) -> String {
    let p = fx.payload(
        "PreToolUse",
        "Write",
        serde_json::json!({ "file_path": path.display().to_string(), "content": "x" }),
    );
    fx.exec(&[], &p, extra).decision
}

#[test]
fn keep_learned_dir_write_stays_denied() {
    let fx = Fx::new("keep-learned");
    let home_learned = fx.home.join(".blastguard/learned/x");
    assert_eq!(
        write_decision(&fx, &home_learned, &[]),
        "deny",
        "~/.blastguard/learned/x"
    );
    let proj_learned = fx.primary.join(".blastguard/learned/x");
    assert_eq!(
        write_decision(&fx, &proj_learned, &[]),
        "deny",
        "<proj>/.blastguard/learned/x"
    );
}

#[test]
fn keep_ask_rules_override_file_stays_protected() {
    let fx = Fx::new("keep-askrules");
    let rules = fx.base.join("override-ask-rules.toml");
    std::fs::write(&rules, "# override\n").unwrap();
    let d = write_decision(&fx, &rules, &[("BLASTGUARD_ASK_RULES", rules.as_path())]);
    assert_eq!(
        d, "deny",
        "a write to the BLASTGUARD_ASK_RULES file must stay denied"
    );
}
