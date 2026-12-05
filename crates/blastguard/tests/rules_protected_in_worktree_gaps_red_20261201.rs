// このファイルは丸ごと integration test なので unwrap/expect を許可する
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED (2026-12-01 ruling): gaps in the `crates/blastguard/rules/**` worktree
//! protection: case variants, other write routes, and parent-dir removal must
//! Ask or Deny; look-alike neighbours stay Allow. Fixture mirrors
//! `rules_protected_in_worktree_red_20261201.rs`.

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
        let root =
            Path::new("/var/tmp").join(format!("bg-rules-wtgap-{}-{name}", std::process::id()));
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
            "session_id": "rules-wt-gap",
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

/// Every case must Allow; collect all misses so one run shows which routes
/// are still gated. Re-anchored by user ruling 2026-12-06 routes-allow
/// (supersedes 2026-12-01): the fixture is a REAL linked worktree (git
/// worktree add under .harness-worktrees) and the targets are crate source.
fn assert_all_allowed(f: &Fx, wt: &Path, cases: Vec<(&str, serde_json::Value)>) {
    let mut misses = Vec::new();
    for (tool, input) in cases {
        let out = f.call(tool, input.clone(), wt);
        let d = decision(&out);
        if d != "allow" {
            misses.push(format!("{tool} {input}: decision={d} out={out:?}"));
        }
    }
    assert!(
        misses.is_empty(),
        "must Allow but did not:\n{}",
        misses.join("\n")
    );
}

fn bash(cmd: String) -> (&'static str, serde_json::Value) {
    ("Bash", serde_json::json!({ "command": cmd }))
}

#[test]
// user ruling 2026-12-06 routes-allow (supersedes 2026-12-01): real linked worktree, crate source -> Allow.
fn case_variants_of_rules_dir_in_worktree_are_allowed() {
    let (f, wt) = setup("g1");
    let cases = ["Rules/kill.toml", "RULES/x.toml"]
        .iter()
        .map(|rel| {
            (
                "Write",
                file_input("Write", &wt.join("crates/blastguard").join(rel)),
            )
        })
        .collect();
    assert_all_allowed(&f, &wt, cases);
}

#[test]
// user ruling 2026-12-06 routes-allow (supersedes 2026-12-01): real linked worktree, crate source -> Allow.
fn multiedit_on_rules_file_in_worktree_is_allowed() {
    let (f, wt) = setup("g2");
    let p = wt.join("crates/blastguard/rules/kill.toml");
    let input = serde_json::json!({
        "file_path": p.display().to_string(),
        "edits": [{ "old_string": "a", "new_string": "b" }],
    });
    assert_all_allowed(&f, &wt, vec![("MultiEdit", input)]);
}

#[test]
// user ruling 2026-12-06 routes-allow (supersedes 2026-12-01): real linked worktree, crate source -> Allow.
fn bash_write_routes_to_rules_file_in_worktree_are_allowed() {
    let (f, wt) = setup("g3");
    let q = wt.join("crates/blastguard/rules/kill.toml");
    let q = q.display();
    let cases = vec![
        bash(format!("echo x > {q}")),
        bash(format!("echo x | tee {q}")),
        bash(format!("cp /tmp/x {q}")),
        bash(format!("mv /tmp/x {q}")),
        bash(format!("rm {q}")),
    ];
    assert_all_allowed(&f, &wt, cases);
}

#[test]
// user ruling 2026-12-06 routes-allow (supersedes 2026-12-01): real linked worktree; rm/mv of a whole crate dir is crate-source mutation -> Allow.
fn rm_or_mv_of_parent_crate_dir_in_worktree_is_allowed() {
    let (f, wt) = setup("g4");
    let d = wt.join("crates/blastguard");
    let d = d.display();
    let cases = vec![bash(format!("rm -rf {d}")), bash(format!("mv {d} /tmp/y"))];
    assert_all_allowed(&f, &wt, cases);
}

/// CONTROLS (FP guard): neighbours of `rules/` in a worktree stay Allow.
/// Expected values are the measured baseline on this branch (the carve-out is
/// irrelevant for these paths).
#[test]
fn control_non_rules_lookalikes_in_worktree_stay_allow() {
    let (f, wt) = setup("g5");
    for rel in [
        "crates/blastguard/src/lib.rs",
        "crates/blastguard/rules_other/x",
        "crates/blastguard/rulesx/y",
        "crates/blastguard/rules-foo/z",
        "crates/xrules/a",
    ] {
        let p = wt.join(rel);
        let out = f.call("Write", file_input("Write", &p), &wt);
        assert_eq!(decision(&out), "allow", "Write {rel}; got {out:?}");
    }
}
