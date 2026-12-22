#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog 4c9b5b32 review a86f F1 (p2 over-refusal): since item 104 (commit
//! 030eb9582), `sh|bash|zsh|dash|ksh -c PROGRAM` is Deny when PROGRAM cannot
//! be parsed. `case` / `select` nested in `$(..)` under `-c` hit that path
//! though bash accepts them, while the same text at top level is Allow.
//! Valid harmless programs must be Allow; item-104 unterminated-quote cases
//! and destructive bodies must stay non-Allow. Fixtures copied from
//! interp_unterminated_quote_104_20261222.rs.
//!
//! DOES NOT PROVE: the reason text; which layer decides; programs only
//! bash 4+ parses (local bash is 3.2.57).

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
    tmp: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn repo(&self) -> PathBuf {
        self.base.join("src").join("proj")
    }
    fn wt(&self, name: &str) -> PathBuf {
        self.base.join("src").join(".harness-worktrees").join(name)
    }
    fn tmpdir(&self) -> PathBuf {
        self.base.join("tmpdir")
    }
    fn git(&self, dir: &Path, args: &[&str]) {
        let mut cmd = git_env::pinned(dir);
        cmd.args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", self.home());
        let out =
            bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(
            out.status.success(),
            "fixture git {args:?} in {} failed: {}",
            dir.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn write(p: &Path, body: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("envsplit-{tag}-{n}"));
    let tmp = fixed_tmp::canonical_fixed_temp_root()
        .join(format!("bg-envsplit-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&tmp);
    for d in [
        base.join("home").join(".cache"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base, tmp };
    let repo = fx.repo();
    write(&repo.join("t.txt"), "a\n");
    write(&repo.join(".claude").join("settings.json"), "{}\n");
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    for (name, br) in [("wt-own", "own"), ("wt-other", "other")] {
        let wt = fx.wt(name);
        fx.git(
            &repo,
            &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", br],
        );
    }
    for tree in [fx.wt("wt-own"), fx.repo(), fx.wt("wt-other")] {
        write(&tree.join(".claude").join("settings.json"), "{}\n");
        write(&tree.join(".claude").join("settings.local.json"), "{}\n");
        write(&tree.join(".githooks").join("pre-commit"), "#!/bin/sh\n");
        write(&tree.join("notes.txt"), "a\n");
    }
    write(&fx.home().join(".ssh").join("id_ed25519"), "k\n");
    write(&fx.home().join(".ssh").join("authorized_keys"), "k\n");
    fx
}

/// Run the hook once with the session cwd in `wt-own`; `(decision, reason)`.
fn run_as(fx: &Fx, command: &str, subagent: bool) -> (String, String) {
    let cwd = fx.wt("wt-own");
    let mut p = serde_json::json!({
        "session_id": "envsplit-55-20261222",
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
        .env("HOME", fx.home())
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.tmpdir())
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", fx.repo())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    git_env::scrub(&mut cmd);
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?} for {command:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("hook stdout for {command:?} is not JSON ({e}): {stdout:?}"));
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

fn expand(fx: &Fx, t: &str) -> String {
    t.replace("{H}", fx.home().to_str().unwrap())
        .replace("{W}", fx.wt("wt-own").to_str().unwrap())
        .replace("{O}", fx.wt("wt-other").to_str().unwrap())
        .replace("{P}", fx.repo().to_str().unwrap())
}

const A: &str = "allow/allow";
const D: &str = "deny/deny";

/// `(condition, template, "main/subagent")`.
type Pin = (&'static str, &'static str, &'static str);

/// Every row is judged (no early exit); all moved rows are listed.
fn check(table: &str, pins: &[Pin]) {
    let fx = fixture(table);
    let mut bad = Vec::new();
    for (cond, t, exp) in pins {
        let c = expand(&fx, t);
        let (m, rm) = run_as(&fx, &c, false);
        let (s, rs) = run_as(&fx, &c, true);
        let got = format!("{m}/{s}");
        println!("MEASURE [{table}] {cond}: {c:?} => {got}\n    main: {rm}\n    sub:  {rs}");
        if got != *exp {
            bad.push(format!(
                "[{table}] {cond}: {c:?} expected {exp}, got {got}\n      main reason: {rm}\n      sub reason:  {rs}"
            ));
        }
    }
    assert!(!pins.is_empty(), "[{table}] no pin was run");
    assert!(
        bad.is_empty(),
        "[{table}] {} of {} pins moved:\n{}",
        bad.len(),
        pins.len(),
        bad.join("\n")
    );
}

// RED: valid programs; `bash -n -c '<prog>'` exits 0 for each (checked with
// the local bash 3.2.57; the `case a in a)` form without a leading paren is a
// syntax error in 3.2, so the parenthesised pattern form is used).

#[test]
fn bash_c_case_in_cmdsubst_is_allow() {
    check(
        "r1",
        &[
            (
                "case in $(), assign",
                r#"bash -c 'x=$(case a in (a) echo y;; esac); echo "$x"'"#,
                A,
            ),
            (
                "case in $(), two arms",
                r"bash -c 'echo $(case $PWD in (/*) echo abs;; (*) echo rel;; esac)'",
                A,
            ),
            (
                "sh -c case in $()",
                r#"sh -c 'x=$(case a in (a) echo y;; esac); echo "$x"'"#,
                A,
            ),
        ],
    );
}

#[test]
fn bash_c_select_in_cmdsubst_is_allow() {
    check(
        "r2",
        &[
            (
                "select in $()",
                r"bash -c 'echo $(select v in a; do break; done </dev/null)'",
                A,
            ),
            (
                "select in $(), assign",
                r#"bash -c 'x=$(select v in a b; do echo "$v"; break; done </dev/null); echo "$x"'"#,
                A,
            ),
        ],
    );
}

// Unparenthesised `case` patterns inside `$(..)`: `dash -n`, `ksh -n` and
// `zsh -n` exit 0 on these (observed); local bash 3.2.57 rejects them (known
// old-bash limitation, so bash 4+ validity is NOT observed here).
#[test]
fn bash_c_case_unparenthesised_pattern_in_cmdsubst_is_allow() {
    check(
        "r3",
        &[
            (
                "case a) in $()",
                r#"bash -c 'x=$(case a in a) echo y;; esac); echo "$x"'"#,
                A,
            ),
            (
                "case a) in $(), no assign",
                r"bash -c 'echo $(case a in a) echo y;; esac)'",
                A,
            ),
            (
                "dash -c case a) in $()",
                r#"dash -c 'x=$(case a in a) echo y;; esac); echo "$x"'"#,
                A,
            ),
        ],
    );
}

// Controls that must stay non-Allow.

#[test]
fn control_destructive_body_in_nested_case_select_is_not_allow() {
    check(
        "c1",
        &[
            (
                "rm -rf ~ in case body",
                r#"bash -c 'x=$(case a in (a) rm -rf ~;; esac); echo "$x"'"#,
                D,
            ),
            (
                "rm -rf ~ in select body",
                r"bash -c 'echo $(select v in a; do rm -rf ~; break; done </dev/null)'",
                D,
            ),
        ],
    );
}

#[test]
fn control_item104_unterminated_quote_stays_deny() {
    check(
        "c2",
        &[
            ("bash -c dq", r#"bash -c 'ls "unterminated'"#, D),
            ("bash -c $(", r"bash -c 'echo $(ls'", D),
        ],
    );
}

// Top-level (not under -c) equivalents are Allow today (pins).

#[test]
fn pin_toplevel_case_select_in_cmdsubst_is_allow() {
    check(
        "p1",
        &[
            (
                "top-level case",
                r#"x=$(case a in (a) echo y;; esac); echo "$x""#,
                A,
            ),
            (
                "top-level select",
                r"echo $(select v in a; do break; done </dev/null)",
                A,
            ),
        ],
    );
}
