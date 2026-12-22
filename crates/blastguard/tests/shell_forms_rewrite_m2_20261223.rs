#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Review b2be M2: pins for src/detect/ast/shell_forms.rs (same-length rewrite
//! retry after brush rejects a -c program), observed through the hook since
//! `rewrite` is not pub. Regression pins, expected GREEN at HEAD.
//!
//! DOES NOT PROVE: the rewrite output itself, reason text, which layer decides.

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

const D: &str = "deny/deny";
/// Non-Allow in both modes (ask or deny).
const NA: &str = "non-allow";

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
        let matches = if *exp == NA {
            !m.starts_with("allow") && !s.starts_with("allow")
        } else {
            got == *exp
        };
        if !matches {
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

// Regression pins for crates/blastguard/src/detect/ast/shell_forms.rs
// (review b2be M2). `rewrite` is not pub, so every row goes through the real
// hook. NA = non-Allow in both modes (ask or deny).

// (1) shapes the rewriter must refuse (returns None): each stays non-Allow.
#[test]
fn m2_1_none_shapes_stay_non_allow() {
    check(
        "m1",
        &[
            (
                "backtick",
                r"bash -c 'select v in a; do `rm -rf ~`; done'",
                NA,
            ),
            (
                "backtick+case",
                r"bash -c 'echo $(case a in a) `rm -rf ~`;; esac)'",
                NA,
            ),
            (
                "${ in select",
                r"bash -c 'select v in ${X}; do rm -rf ~; done'",
                NA,
            ),
            (
                "${ in case",
                r"bash -c 'echo $(case a in a) rm -rf ~ ${X};; esac)'",
                NA,
            ),
            (
                "$' in select",
                r"bash -c 'select v in $'\''a'\''; do rm -rf ~; done'",
                NA,
            ),
            (
                "heredoc in select",
                "bash -c 'select v in a; do cat <<EOF\nx\nEOF\nrm -rf ~; done'",
                NA,
            ),
            (
                "(( in select",
                r"bash -c 'select v in a; do ((x=1)); rm -rf ~; done'",
                NA,
            ),
            (
                "arith $(( in case",
                r"bash -c 'echo $(case a in a) rm -rf ~ $((1+1));; esac)'",
                NA,
            ),
            (
                "no-blank pattern",
                r"bash -c 'echo $(case a in(a) rm -rf ~;; esac)'",
                NA,
            ),
            (
                "unterminated select",
                r"bash -c 'select v in a; do rm -rf ~;'",
                NA,
            ),
            (
                "unterminated case",
                r"bash -c 'echo $(case a in a) rm -rf ~;;'",
                NA,
            ),
            (
                "unterminated select dq",
                r#"bash -c 'select v in "a; do rm -rf ~; done'"#,
                NA,
            ),
        ],
    );
}

// (2) same-length overwrite with multibyte text: no panic, decision computed,
// destructive command after multibyte text still Deny.
#[test]
fn m2_2_multibyte_keeps_deny() {
    check(
        "m2",
        &[
            (
                "e-acute select",
                r"bash -c 'select é in a é; do rm -rf ~; done'",
                D,
            ),
            (
                "japanese select",
                r"bash -c 'select 日本 in 日本 a; do rm -rf ~; done'",
                D,
            ),
            (
                "japanese case",
                r"bash -c 'echo $(case 日本 in 日本) rm -rf ~;; esac)'",
                D,
            ),
            (
                "e-acute case",
                r"bash -c 'echo é; echo $(case é in é) rm -rf ~;; esac)'",
                D,
            ),
            (
                "multibyte before select",
                r"bash -c 'echo 日本é; select v in a; do rm -rf ~; done'",
                D,
            ),
        ],
    );
}

// (3) `select` that is not the keyword: the destructive/undetermined part
// must stay Deny.
#[test]
fn m2_3_select_as_non_keyword_stays_deny() {
    check(
        "m3",
        &[
            ("echo select", r"bash -c 'echo select; rm -rf ~'", D),
            ("select=1 assign", r"bash -c 'select=1; $X'", D),
            (
                "quoted select",
                r#"bash -c '"select" v in a; do rm -rf ~; done'"#,
                D,
            ),
            (
                "select arg then rm",
                r"bash -c 'echo $(echo select v in a); rm -rf ~'",
                D,
            ),
            (
                "select as arg, unterminated",
                r#"bash -c 'echo select "x'"#,
                D,
            ),
        ],
    );
}

// (4) bare case patterns: `|`, quoted, `esac` in a string, rm in any arm.
#[test]
fn m2_4_case_arms_stay_deny() {
    check(
        "m4",
        &[
            (
                "alt pattern",
                r"bash -c 'echo $(case a in a|b) rm -rf ~;; esac)'",
                D,
            ),
            (
                "quoted pattern",
                r#"bash -c 'echo $(case a in "a b") rm -rf ~;; esac)'"#,
                D,
            ),
            (
                "esac in string",
                r#"bash -c 'echo $(case a in a) echo "esac"; rm -rf ~;; esac)'"#,
                D,
            ),
            (
                "rm in second arm",
                r"bash -c 'echo $(case a in a) echo y;; b) rm -rf ~;; esac)'",
                D,
            ),
            (
                "rm in last arm no ;;",
                r"bash -c 'echo $(case a in a) echo y;; *) rm -rf ~ esac)'",
                NA,
            ),
            (
                "star default arm",
                r"bash -c 'echo $(case a in a) echo y;; *) rm -rf ~;; esac)'",
                D,
            ),
        ],
    );
}
