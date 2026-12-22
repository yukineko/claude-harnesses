#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review 3b4d L1-L5 (p2 fail-open): an undetermined payload behind a wrapper
//! (flock -c, taskset/chrt/watch/flock `sh -c`, watch's shell operand, chrt
//! deadline options, attached non-literal option values) must get the final
//! hook decision of its bare sibling `"$X"` (deny/deny). Measured at the FINAL
//! hook decision (main/subagent permissionDecision), not the detect layer.
//! Fixture helpers are copied from `wrapper_command_word_c8b42_20261223.rs`.
//!
//! DOES NOT PROVE: the reason text; which layer decides; wrappers not listed
//! here (`sudo`/`doas` are privileged and out of scope).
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

// Review 3b4d L1-L5: an undetermined payload behind a wrapper must get the
// final decision of bare "$X" (deny/deny). RED rows are those that measure
// allow/allow at HEAD (3b4dddd09); see the commit report for the table.

#[test]
fn bare_variable_command_word_is_deny_pin() {
    check("b1", &[("bare", r#""$X""#, D)]);
}

#[test]
fn l1_flock_dash_c_undetermined_payload_is_deny() {
    check(
        "l1",
        &[
            ("-c dq", r#"flock /tmp/l -c "$X""#, D),
            ("-c sq", r"flock /tmp/l -c '$X'", D),
            ("--command dq", r#"flock /tmp/l --command "$X""#, D),
            ("-c sq compound", r"flock /tmp/l -c 'echo a; $X'", D),
        ],
    );
}

#[test]
fn l3_wrapped_sh_dash_c_undetermined_payload_is_deny() {
    check(
        "l3",
        &[
            ("taskset", r#"taskset 1 sh -c "$X""#, D),
            ("chrt", r#"chrt -f 1 sh -c "$X""#, D),
            ("watch", r"watch sh -c '$X'", D),
            ("flock", r#"flock /tmp/l sh -c "$X""#, D),
        ],
    );
}

#[test]
fn l4_chrt_deadline_options_undetermined_command_is_deny() {
    check(
        "l4",
        &[(
            "chrt -d",
            r#"chrt -d --sched-runtime 5 --sched-deadline 10 --sched-period 10 0 "$X""#,
            D,
        )],
    );
}

#[test]
fn l5_watch_operand_is_shell_evaluated_deny() {
    check(
        "l5",
        &[
            ("compound", r"watch 'ls; $X'", D),
            ("single", r"watch '$X'", D),
        ],
    );
}

#[test]
fn l2_attached_nonliteral_option_value_is_deny() {
    check(
        "l2",
        &[
            ("timeout -k", r#"timeout -k"$K" 5 "$X""#, D),
            ("timeout -s", r#"timeout -s"$S" 5 "$X""#, D),
            ("timeout --signal=", r#"timeout --signal="$S" 5 "$X""#, D),
            ("flock -w", r#"flock -w"$W" /tmp/l "$X""#, D),
        ],
    );
}

#[test]
fn controls_literal_payloads_stay_allow() {
    check(
        "c1",
        &[
            ("flock -c", r"flock /tmp/l -c 'ls'", A),
            ("taskset sh -c", r"taskset 1 sh -c 'ls'", A),
            ("chrt sh -c", r"chrt -f 1 sh -c 'ls'", A),
            ("watch operand", r"watch 'ls -l'", A),
            ("watch -x", r"watch -x ls", A),
            ("timeout -k", r"timeout -k 5 5 ls", A),
            ("flock -w", r"flock -w 3 /tmp/l ls", A),
            (
                "chrt -d",
                r"chrt -d --sched-runtime 5 --sched-deadline 10 --sched-period 10 0 ls",
                A,
            ),
        ],
    );
}
