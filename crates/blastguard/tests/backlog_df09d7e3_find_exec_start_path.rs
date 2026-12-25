#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! backlog df09d7e3: `{}` of `find ... -exec|-execdir|-ok rm` stands for an entry under find's
//! start points, not for an entry of the cwd. With cwd = main checkout,
//! `find /tmp -maxdepth 1 \( -name ... \) -exec rm -rf {} +` was denied as `<main>/{}`.
//!
//! Proves: the verdict of the real hook binary (nothing is executed) for the commands listed
//! here, with cwd = a fixture main checkout.
//!
//! Does not prove: anything about `-delete`; `-okdir`; start points given by an expansion or a
//! symlink; linked worktree or unrelated cwd; system path starts other than `/etc`; that a deny
//! is raised for the start point's own reason (the reason text is not asserted).
//!
//! The fixture lives under CARGO_TARGET_TMPDIR, not /tmp, so that the `/tmp` start points do not
//! contain the fixture checkout (as in the report, where the checkout is under the home
//! directory). If the target directory itself is under /tmp, that premise fails and `Fx::new`
//! panics.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("bg-df09-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        assert!(!base.starts_with("/tmp"), "fixture must not be under /tmp");
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join("docs")).unwrap();
        std::fs::write(m.join("docs/f"), "x\n").unwrap();
        std::fs::write(m.join("README"), "x\n").unwrap();
        fx.git(&["init", "-q", "-b", "main"]);
        fx.git(&["add", "-A"]);
        fx.git(&["commit", "-q", "-m", "init"]);
        fx
    }
    fn git(&self, args: &[&str]) {
        let mut c = Command::new("git");
        git_env::scrub(&mut c)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .current_dir(self.main())
            .env("HOME", self.home())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let o =
            bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(o.status.success(), "git {args:?} failed: {o:?}");
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn main(&self) -> PathBuf {
        self.base.join("main")
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// ("allow" | "deny" | "ask", reason) from the real hook binary, cwd = main checkout.
fn bash(fx: &Fx, cmd: &str) -> (String, String) {
    let payload = serde_json::json!({
        "session_id": "backlog-df09d7e3",
        "hook_event_name": "PreToolUse",
        "cwd": fx.main(),
        "tool_name": "Bash",
        "tool_input": { "command": cmd },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.home())
        .env("CLAUDE_PROJECT_DIR", fx.main())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(fx.main());
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must exit 0: {out:?}");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim())
        .unwrap_or_else(|e| panic!("unparseable hook stdout ({e}): {s}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

/// Judges every command (`{M}` = main checkout) and reports all mismatches at once.
fn expect(name: &str, want: &str, cmds: &[&str]) {
    let fx = Fx::new(name);
    let m = fx.main().display().to_string();
    let bad: Vec<String> = cmds
        .iter()
        .filter_map(|c| {
            let cmd = c.replace("{M}", &m);
            let (got, why) = bash(&fx, &cmd);
            (got != want).then(|| format!("want {want}, got {got}: {cmd}\n    {why}"))
        })
        .collect();
    assert!(bad.is_empty(), "\n{}", bad.join("\n"));
}

#[test]
#[ignore = "backlog df09d7e3: RED until fixed"]
fn allow_exec_under_tmp_maxdepth_name() {
    expect(
        "a1",
        "allow",
        &["find /tmp -maxdepth 1 -name 'x-*' -exec rm -rf {} +"],
    );
}

#[test]
#[ignore = "backlog df09d7e3: RED until fixed"]
fn allow_exec_under_tmp_grouped_names_as_reported() {
    expect(
        "a2",
        "allow",
        &["find /tmp -maxdepth 1 \\( -name 'backlog-ce-*' -o -name 'x-*' \\) -exec rm -rf {} +"],
    );
}

#[test]
#[ignore = "backlog df09d7e3: RED until fixed"]
fn allow_exec_under_tmp_without_maxdepth() {
    expect(
        "a3",
        "allow",
        &["find /tmp -name 'x-*' -exec rm -rf {} \\;"],
    );
}

#[test]
fn allow_exec_under_two_tmp_start_points() {
    expect("a4", "allow", &["find /tmp/a /tmp/b -exec rm {} +"]);
}

#[test]
#[ignore = "backlog df09d7e3: RED until fixed"]
fn allow_execdir_and_ok_under_tmp() {
    expect(
        "a5",
        "allow",
        &[
            "find /tmp -maxdepth 1 -name 'x-*' -execdir rm -rf {} +",
            "find /tmp -maxdepth 1 -name 'x-*' -ok rm -rf {} \\;",
        ],
    );
}

#[test]
fn deny_start_point_is_cwd_based() {
    expect(
        "d1",
        "deny",
        &[
            "find . -exec rm -rf {} +",
            "find -exec rm -rf {} +",
            "find . -name 'x-*' -exec rm -rf {} +",
            "find -name 'x-*' -exec rm -rf {} +",
            "find docs/.. -name 'x-*' -exec rm -rf {} +",
            "find \"$PWD\" -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_start_point_is_main_checkout() {
    expect(
        "d2",
        "deny",
        &[
            "find {M} -exec rm -rf {} +",
            "find {M} -name 'x-*' -exec rm -rf {} +",
            "find {M} -maxdepth 1 -name 'x-*' -exec rm -rf {} \\;",
        ],
    );
}

#[test]
fn deny_start_point_is_system_path() {
    expect(
        "d3",
        "deny",
        &[
            "find /etc -exec rm -rf {} +",
            "find /etc -name 'x-*' -exec rm -rf {} +",
        ],
    );
}

#[test]
fn deny_when_any_start_point_is_protected() {
    expect(
        "d4",
        "deny",
        &[
            "find /tmp {M} -exec rm -rf {} +",
            "find /tmp {M} -name 'x-*' -exec rm -rf {} +",
            "find {M} /tmp -name 'x-*' -exec rm -rf {} +",
        ],
    );
}
