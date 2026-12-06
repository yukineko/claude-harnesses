// このファイルは丸ごと integration test なので unwrap/expect を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-01 ruling): `crates/blastguard/rules/**` stays a protected path
//! EVEN inside a linked worktree checkout (overrides the 2026-10-03 worktree
//! exemption for this path only). Writes there Ask; non-rules paths in the same
//! worktree stay Allow; reads stay Allow.

#[path = "support/bounded.rs"]
mod bounded;

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

const CALL_DEADLINE: Duration = Duration::from_secs(20);

struct Fx {
    base: PathBuf,
    home: PathBuf,
    repo: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root = Path::new("/var/tmp").join(format!("bg-rules-wt-{}-{name}", std::process::id()));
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
        f
    }

    fn git(&self, args: &[&str]) {
        let mut cmd = Command::new("git");
        cmd.arg("-C")
            .arg(&self.repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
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

    fn call(&self, tool: &str, input: serde_json::Value, cwd: &Path) -> String {
        let payload = serde_json::json!({
            "session_id": "rules-wt",
            "cwd": cwd.display().to_string(),
            "tool_name": tool,
            "tool_input": input,
        })
        .to_string();
        let mut cmd = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_blastguard")));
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
        // re-anchored: ruling 2026-12-04 Ask eradication. A former Ask prints
        // as a marked deny; this test's "ask" still names the detector's Ask.
        "ask"
    } else if out.contains(r#""permissionDecision":"deny""#) {
        "deny"
    } else if out.contains(r#""permissionDecision":"ask""#) {
        "ask"
    } else {
        "unparsed"
    }
}

fn setup(name: &str) -> (Fx, PathBuf) {
    let f = Fx::new(name);
    f.git(&["init", "-q", "-b", "main"]);
    std::fs::create_dir_all(f.repo.join("crates/blastguard/rules")).unwrap();
    std::fs::write(f.repo.join("crates/blastguard/rules/kill.toml"), "a\n").unwrap();
    std::fs::write(f.repo.join("a.txt"), "x\n").unwrap();
    f.git(&["add", "-A"]);
    f.git(&["commit", "-q", "-m", "init"]);
    // The worktree storage root is `dirname(project)/.harness-worktrees`
    // (src/scope.rs); only a checkout there counts as "in a worktree checkout".
    std::fs::create_dir_all(f.base.join(".harness-worktrees")).unwrap();
    let wt = f.base.join(".harness-worktrees/wt1");
    f.git(&["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "feat"]);
    std::fs::create_dir_all(wt.join("crates/blastguard/src")).unwrap();
    std::fs::create_dir_all(wt.join("crates/blastguard/tests")).unwrap();
    (f, wt)
}

fn file_input(tool: &str, path: &Path) -> serde_json::Value {
    let p = path.display().to_string();
    match tool {
        "Write" => serde_json::json!({ "file_path": p, "content": "x\n" }),
        _ => serde_json::json!({ "file_path": p, "old_string": "a", "new_string": "b" }),
    }
}

#[test]
fn rules_file_writes_in_worktree_allow() {
    // user ruling 2026-12-06 routes-allow (supersedes 2026-12-01): real linked
    // worktree (git worktree add), crate source -> Allow.
    let (f, wt) = setup("r1");
    // Collect every miss so one run shows which write routes are still gated.
    let mut misses = Vec::new();
    for name in ["kill.toml", "new.toml"] {
        let p = wt.join("crates/blastguard/rules").join(name);
        for tool in ["Write", "Edit"] {
            let out = f.call(tool, file_input(tool, &p), &wt);
            if decision(&out) != "allow" {
                misses.push(format!("{tool} rules/{name}: {out:?}"));
            }
        }
        let q = p.display();
        for cmd in [format!("echo x >> {q}"), format!("sed -i '' s/a/b/ {q}")] {
            let out = f.call("Bash", serde_json::json!({ "command": cmd }), &wt);
            if decision(&out) != "allow" {
                misses.push(format!("`{cmd}`: {out:?}"));
            }
        }
    }
    assert!(
        misses.is_empty(),
        "must Allow but did not:\n{}",
        misses.join("\n")
    );
}

#[test]
fn non_rules_paths_in_worktree_stay_allow() {
    let (f, wt) = setup("r2");
    for rel in [
        "crates/blastguard/src/lib.rs",
        "crates/blastguard/tests/x.rs",
    ] {
        let p = wt.join(rel);
        for tool in ["Write", "Edit"] {
            let out = f.call(tool, file_input(tool, &p), &wt);
            assert_eq!(
                decision(&out),
                "allow",
                "{tool} on worktree {rel}; got {out:?}"
            );
        }
    }
}

#[test]
fn rules_file_reads_in_worktree_stay_allow() {
    let (f, wt) = setup("r3");
    let q = wt.join("crates/blastguard/rules/kill.toml");
    let q = q.display();
    for cmd in [format!("cat {q}"), format!("grep x {q}")] {
        let out = f.call("Bash", serde_json::json!({ "command": cmd }), &wt);
        assert_eq!(decision(&out), "allow", "`{cmd}` read; got {out:?}");
    }
}
