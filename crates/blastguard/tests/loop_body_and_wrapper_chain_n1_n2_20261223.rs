#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review b2be M1: an undetermined command word (`$UNSET`, `"$X"`) in a
//! for/select/while body is Allow when the loop's word list (or condition)
//! contains a command substitution, while the same body with a literal word
//! list is Deny. Since a610c00b3 rewrites `select`->`for` for -c payloads,
//! select forms under `sh -c` regressed from Deny to Allow too. Every RED
//! row must reach the same decision as `for v in a; do $UNSET; done`.
//! Harness copied from interp_nested_case_select_a86f_20261223.rs (FINAL
//! hook decision, main/subagent).
//!
//! DOES NOT PROVE: the reason text; which layer decides; bash 4+ only forms.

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

// Baselines: bare undetermined command word. Must stay Deny (pin).
#[test]
fn pin_bare_undetermined_word_is_deny() {
    check(
        "b1",
        &[
            ("bare quoted", r#""$X""#, D),
            ("bare unquoted", r"$X", D),
            ("literal one-word for", r"for f in a; do $X; done", D),
        ],
    );
}

/// N1: undetermined command word in loop bodies of several shapes.
#[test]
fn n1_loop_body_undetermined_word_is_not_allow() {
    check(
        "n1",
        &[
            ("for 2 literal words", r"for f in a b; do $X; done", D),
            ("for 3 words quoted", r#"for f in a b c; do "$X"; done"#, D),
            (
                "nested for",
                r"for f in $(ls); do for g in a b; do $f; done; done",
                D,
            ),
            ("while read", r"while read l; do $l; done < f", D),
            (
                "declare -i then for",
                r"declare -i v; for v in a; do $X; done",
                D,
            ),
            (
                "cmdsubst assign then run",
                r"for v in $(ls); do v=$(cat f); $v; done",
                D,
            ),
            (
                "select under sh -c",
                r"sh -c 'select f in a b; do $X; done'",
                D,
            ),
            ("bare select", r"select f in a b; do $X; done", D),
        ],
    );
}

/// N2: undetermined command word behind chained wrappers.
#[test]
fn n2_chained_wrapper_undetermined_word_is_not_allow() {
    check(
        "n2",
        &[
            ("nohup flock -c", r#"nohup flock /tmp/l -c "$X""#, D),
            ("env flock -c", r#"env flock /tmp/l -c "$X""#, D),
            ("timeout flock -c", r#"timeout 5 flock /tmp/l -c "$X""#, D),
            ("nice flock -c list", r"nice flock /tmp/l -c 'ls; $X'", D),
            ("timeout --", r#"timeout 5 -- "$X""#, D),
            ("taskset --", r#"taskset -c 0 -- "$X""#, D),
            ("chrt --", r#"chrt --rr 5 -- "$X""#, D),
            ("flock --comm", r#"flock /tmp/l --comm "$X""#, D),
        ],
    );
}

#[test]
fn controls_determined_stay_allow() {
    check(
        "c1",
        &[
            ("for echo", r#"for f in a b; do echo "$f"; done"#, A),
            (
                "while read echo",
                r#"while read l; do echo "$l"; done < f"#,
                A,
            ),
            (
                "nested ls",
                r#"for f in a b; do for g in c d; do ls "$f/$g"; done; done"#,
                A,
            ),
            ("nohup flock ls", r"nohup flock /tmp/l -c 'ls'", A),
            ("timeout -- ls", r"timeout 5 -- ls", A),
        ],
    );
}
