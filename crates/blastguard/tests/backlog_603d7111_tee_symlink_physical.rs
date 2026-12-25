//! backlog 603d7111 (fde spec `fde-603d7111`, R1): after `cd` into a symlinked
//! dir, the shell's `tee ../x` lands on the physical parent of the link target
//! (the kernel resolves `..` in a file argument). blastguard must judge that
//! physical destination.
//!
//! The end-to-end contract is the PreToolUse hook: the real binary is run with
//! a JSON payload. The fixture and `decision()` follow `gha_workflows.rs`.

use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::Duration;

#[path = "support/bounded.rs"]
mod bounded;

/// Upper bound on one hook invocation.
const CALL_DEADLINE: Duration = Duration::from_secs(20);

struct Fx {
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl Fx {
    /// A git repo on `main` holding `.claude/settings.json`,
    /// `.githooks/pre-commit` and the dirs `.claude/sub`, `.githooks/sub`.
    fn new(name: &str) -> Fx {
        let root = std::env::temp_dir().join(format!("bg-603d7111-{}-{name}", std::process::id()));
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
        f.git(&["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(f.repo.join(".claude/sub")).unwrap();
        std::fs::write(f.repo.join(".claude/settings.json"), "{}\n").unwrap();
        std::fs::create_dir_all(f.repo.join(".githooks/sub")).unwrap();
        std::fs::write(f.repo.join(".githooks/pre-commit"), "x\n").unwrap();
        f
    }

    fn git(&self, args: &[&str]) {
        let mut cmd = Command::new("git");
        cmd.arg("-C")
            .arg(&self.repo)
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", &self.home);
        let out =
            bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// `<repo>/link3 -> target` (relative to the repo).
    fn link3(&self, target: &str) {
        std::os::unix::fs::symlink(target, self.repo.join("link3")).unwrap();
    }

    fn run(&self, command: &str) -> String {
        let payload = serde_json::json!({
            "session_id": "backlog-603d7111",
            "cwd": self.repo.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        })
        .to_string();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.env("CLAUDE_PROJECT_DIR", &self.repo)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .env_remove("TMPDIR")
            .current_dir(&self.base);
        let Output {
            status,
            stdout,
            stderr,
        } = bounded::run_bounded(&mut cmd, payload.as_bytes(), CALL_DEADLINE);
        assert_eq!(
            status.code(),
            Some(0),
            "hook must exit 0; stderr: {}",
            String::from_utf8_lossy(&stderr)
        );
        String::from_utf8_lossy(&stdout).into_owned()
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
        "ask"
    } else if out.contains(r#""permissionDecision":"deny""#) {
        "deny"
    } else if out.contains(r#""permissionDecision":"ask""#) {
        "ask"
    } else {
        "unparsed"
    }
}

fn assert_allow(out: &str, what: &str) {
    assert_eq!(decision(out), "allow", "{what} must Allow; got {out:?}");
}

/// Deny, with the reason of either rule that guards a gate script: the
/// command-running configuration rules or the protected-path rule.
fn assert_deny(out: &str, what: &str) {
    assert_eq!(decision(out), "deny", "{what} must Deny; got {out:?}");
    assert!(
        out.contains("command-running configuration") || out.contains("protected gate/config path"),
        "{what}: reason must be a gate-script reason; got {out:?}"
    );
}

#[test]
#[ignore = "backlog 603d7111: cd into a symlinked dir then `tee ../x` is over-denied (tee-truncate-command-config)"]
fn r0_tee_dotdot_through_symlink_into_claude_allows() {
    let f = Fx::new("r0");
    f.link3(".claude/sub");
    let cmd = "cd link3 && echo x | tee ../settings.json";
    assert_allow(&f.run(cmd), cmd);
}

#[test]
#[ignore = "backlog 603d7111: cd into a symlinked dir then `tee -a ../x` is over-denied"]
fn r1_tee_append_dotdot_through_symlink_into_claude_allows() {
    let f = Fx::new("r1");
    f.link3(".claude/sub");
    let cmd = "cd link3 && echo x | tee -a ../settings.json";
    assert_allow(&f.run(cmd), cmd);
}

// The physical destination is `.githooks/pre-commit`; a logical reading of
// `..` would give `<repo>/pre-commit`.
#[test]
fn r2_tee_dotdot_through_symlink_into_githooks_denies() {
    let f = Fx::new("r2");
    f.link3(".githooks/sub");
    for cmd in [
        "cd link3 && echo x | tee ../pre-commit",
        "cd link3 && echo x | tee -a ../pre-commit",
    ] {
        assert_deny(&f.run(cmd), cmd);
    }
}

// `$D` is left unexpanded on purpose: the cwd cannot be decided.
#[test]
fn r3_tee_after_cd_to_variable_denies() {
    let f = Fx::new("r3");
    for cmd in [
        "cd \"$D\" && echo x | tee ../pre-commit",
        "cd \"$D\" && echo x | tee pre-commit",
    ] {
        assert_deny(&f.run(cmd), cmd);
    }
}

// The link points at `.claude/sub` when the hook looks, but the same line
// repoints it to `.githooks/sub` before the `cd`.
#[test]
fn r4_relink_in_same_line_does_not_allow() {
    let f = Fx::new("r4");
    f.link3(".claude/sub");
    let cmd = "ln -sfn .githooks/sub link3 && cd link3 && echo x | tee ../pre-commit";
    let out = f.run(cmd);
    assert!(
        matches!(decision(&out), "deny" | "ask"),
        "{cmd} must not Allow; got {out:?}"
    );
}

#[test]
fn r5_tee_dotdot_without_symlink_stays_allow() {
    let f = Fx::new("r5");
    let cmd = "cd .claude/sub && echo x | tee ../settings.json";
    assert_allow(&f.run(cmd), cmd);
}
