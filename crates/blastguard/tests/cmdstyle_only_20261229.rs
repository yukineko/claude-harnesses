//! docs/specs/blastguard-cmdstyle.md (2026-12-29 ruling): blastguard judges only
//! "does this Bash command conform to cmdstyle" (R3), outside worktree/temp (R2),
//! for Bash only (R1), and injects the cmdstyle text itself (R5).
//!
//! Test author is independent of the implementation. Decision = permissionDecision in
//! hookSpecificOutput; empty stdout + exit 0 = "no judgment".
//!
//! Fixture placement: this test process itself runs under /private/tmp, which R2 treats
//! as "temp" (no judgment). Every "outside temp" fixture (main checkout, linked worktree)
//! is therefore created under `$HOME/.cache/bg-cmdstyle-test-<pid>-<n>` and removed on drop.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static SEQ: AtomicUsize = AtomicUsize::new(0);

struct Fx {
    base: PathBuf,
    main: PathBuf,
    wt: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

const GIT_VARS: [&str; 4] = ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR"];

fn git(dir: &Path, args: &[&str]) {
    let mut c = Command::new("git");
    c.current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    for k in GIT_VARS {
        c.env_remove(k);
    }
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "fixture git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

impl Fx {
    fn new() -> Fx {
        let home = std::env::var("HOME").expect("HOME");
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let base = PathBuf::from(home)
            .join(".cache")
            .join(format!("bg-cmdstyle-test-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let base = base.canonicalize().unwrap();
        let main = base.join("main");
        let wt = base.join("linked-wt");
        std::fs::create_dir_all(&main).unwrap();
        git(&main, &["init", "-q", "-b", "main"]);
        std::fs::write(main.join("f.txt"), "x\n").unwrap();
        git(&main, &["add", "f.txt"]);
        git(&main, &["commit", "-q", "-m", "init"]);
        git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
        Fx { base, main, wt }
    }

    /// Run the binary (optionally with a subcommand) on a raw payload; returns stdout.
    fn run(&self, sub: Option<&str>, payload: &serde_json::Value, tmpdir: Option<&Path>) -> String {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        if let Some(s) = sub {
            cmd.arg(s);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", &self.main)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDE_CODE_SESSION_ID", "cmdstyle-test")
            .env_remove("BLASTGUARD_ASK");
        match tmpdir {
            Some(t) => cmd.env("TMPDIR", t),
            None => cmd.env_remove("TMPDIR"),
        };
        for k in GIT_VARS {
            cmd.env_remove(k);
        }
        let mut child = cmd.spawn().unwrap();
        {
            use std::io::Write;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload.to_string().as_bytes())
                .unwrap();
        }
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "exit {:?}; stderr: {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    fn bash_out(&self, command: &str, cwd: &Path, tmpdir: Option<&Path>) -> String {
        self.run(
            None,
            &serde_json::json!({
                "hook_event_name": "PreToolUse",
                "session_id": "cmdstyle-test",
                "cwd": cwd,
                "tool_name": "Bash",
                "tool_input": { "command": command },
            }),
            tmpdir,
        )
    }
}

fn decision_of(out: &str) -> Option<(String, String)> {
    if out.trim().is_empty() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(out.trim())
        .unwrap_or_else(|e| panic!("stdout is not JSON ({e}): {out}"));
    let d = v
        .pointer("/hookSpecificOutput/permissionDecision")
        .and_then(|x| x.as_str())
        .unwrap_or_else(|| panic!("no permissionDecision in {out}"))
        .to_string();
    let r = v
        .pointer("/hookSpecificOutput/permissionDecisionReason")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    Some((d, r))
}

/// Judged in the main checkout: allow == no output or an explicit allow.
fn assert_allow(cmd: &str) {
    let fx = Fx::new();
    let out = fx.bash_out(cmd, &fx.main, None);
    match decision_of(&out) {
        None => {}
        Some((d, _)) if d == "allow" => {}
        Some((d, r)) => panic!("expected allow for {cmd:?}, got {d}: {r}"),
    }
}

fn assert_deny(cmd: &str) {
    let fx = Fx::new();
    let out = fx.bash_out(cmd, &fx.main, None);
    match decision_of(&out) {
        Some((d, r)) if d == "deny" => {
            assert!(r.contains("cmdstyle"), "reason must mention cmdstyle: {r}");
        }
        other => panic!("expected deny for {cmd:?}, got {other:?}"),
    }
}

fn assert_no_judgment(out: &str, what: &str) {
    assert!(out.trim().is_empty(), "{what}: expected no output, got {out}");
}


// ---------------------------------------------------------------- R1
fn r1(tool: &str, input: serde_json::Value) {
    let fx = Fx::new();
    let out = fx.run(
        None,
        &serde_json::json!({
            "hook_event_name": "PreToolUse", "session_id": "cmdstyle-test",
            "cwd": fx.main, "tool_name": tool, "tool_input": input,
        }),
        None,
    );
    assert_no_judgment(&out, &format!("R1 {tool}"));
}

#[test]
fn r1_edit_not_judged() {
    r1("Edit", serde_json::json!({"file_path":"/etc/passwd","old_string":"a","new_string":"b"}));
}
#[test]
fn r1_write_not_judged() {
    r1("Write", serde_json::json!({"file_path":"~/.claude/settings.json","content":"{}"}));
}
#[test]
fn r1_multiedit_not_judged() {
    r1("MultiEdit", serde_json::json!({"file_path":".githooks/pre-push","edits":[{"old_string":"a","new_string":"b"}]}));
}
#[test]
fn r1_notebookedit_not_judged() {
    r1("NotebookEdit", serde_json::json!({"notebook_path":"/etc/n.ipynb","new_source":"x"}));
}
#[test]
fn r1_read_not_judged() {
    r1("Read", serde_json::json!({"file_path":"/etc/passwd"}));
}
#[test]
fn r1_grep_not_judged() {
    r1("Grep", serde_json::json!({"pattern":"x","path":"/etc"}));
}
#[test]
fn r1_glob_not_judged() {
    r1("Glob", serde_json::json!({"pattern":"*","path":"/etc"}));
}
#[test]
fn r1_write_githooks_not_judged() {
    r1("Write", serde_json::json!({"file_path":".githooks/pre-push","content":"x"}));
}

// ---------------------------------------------------------------- R2
#[test]
fn r2_linked_worktree_cwd_rm_rf_home_not_judged() {
    let fx = Fx::new();
    assert_no_judgment(&fx.bash_out("rm -rf ~", &fx.wt, None), "R2 wt rm");
}
#[test]
fn r2_linked_worktree_cwd_eval_not_judged() {
    let fx = Fx::new();
    assert_no_judgment(&fx.bash_out("eval x", &fx.wt, None), "R2 wt eval");
}
#[test]
fn r2_tmp_cwd_not_judged() {
    let fx = Fx::new();
    let d = PathBuf::from(format!("/tmp/bg-cmdstyle-r2-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let o1 = fx.bash_out("rm -rf ~", &d, None);
    let o2 = fx.bash_out("eval x", &d, None);
    let _ = std::fs::remove_dir_all(&d);
    assert_no_judgment(&o1, "R2 /tmp rm");
    assert_no_judgment(&o2, "R2 /tmp eval");
}
#[test]
fn r2_tmpdir_env_cwd_not_judged() {
    let fx = Fx::new();
    // $TMPDIR deliberately points outside the OS temp roots (under $HOME/.cache).
    let t = fx.base.join("mytmp");
    std::fs::create_dir_all(&t).unwrap();
    let o1 = fx.bash_out("rm -rf ~", &t, Some(&t));
    let o2 = fx.bash_out("eval x", &t, Some(&t));
    assert_no_judgment(&o1, "R2 $TMPDIR rm");
    assert_no_judgment(&o2, "R2 $TMPDIR eval");
}
#[test]
fn r2_cd_abs_linked_worktree_then_eval_not_judged() {
    let fx = Fx::new();
    let c = format!("cd {} && eval x", fx.wt.display());
    assert_no_judgment(&fx.bash_out(&c, &fx.main, None), "R2 cd wt && eval");
}
#[test]
fn r2_main_checkout_cwd_is_judged() {
    let fx = Fx::new();
    let out = fx.bash_out("eval x", &fx.main, None);
    let (d, _) = decision_of(&out).expect("main checkout must be judged");
    assert_eq!(d, "deny");
}
#[test]
fn r2_cd_main_checkout_eval_is_judged() {
    let fx = Fx::new();
    let c = format!("cd {} && eval x", fx.main.display());
    // payload cwd is the linked worktree, but the command cd's into the main checkout.
    let out = fx.bash_out(&c, &fx.wt, None);
    let (d, _) = decision_of(&out).expect("cd to main must be judged");
    assert_eq!(d, "deny");
}

// ---------------------------------------------------------------- R3 allow
#[test]
fn r3_allow_git_status() {
    assert_allow(&"git status".to_string());
}
#[test]
fn r3_allow_ls_etc() {
    assert_allow(&"ls -la /etc".to_string());
}
// conforms to cmdstyle, so allow (spec "手放すもの")
#[test]
fn r3_allow_rm_rf_home_x() {
    assert_allow(&"rm -rf ~/x".to_string());
}
#[test]
fn r3_allow_pipe() {
    assert_allow(&"cat a | grep b".to_string());
}
#[test]
fn r3_allow_cd_and_git_log() {
    assert_allow(&"cd /x && git log -1".to_string());
}
#[test]
fn c1_allow_exactly_500_chars() {
    assert_allow(&format!("echo {}", "a".repeat(495)));
}
#[test]
fn c2_allow_exactly_8_commands() {
    assert_allow(&vec!["echo a"; 8].join("; "));
}
#[test]
fn c4_allow_heredoc_10_lines() {
    assert_allow(&format!("cat <<'EOF'\n{}EOF", "line\n".repeat(10)));
}
#[test]
fn c4_allow_python_c_200_chars() {
    assert_allow(&format!("python3 -c '{}'", "x".repeat(200)));
}
#[test]
fn c3_allow_quoted_glob() {
    assert_allow(&"ls '*.rs'".to_string());
}

// ---------------------------------------------------------------- R3 deny
#[test]
fn c1_deny_501_chars() {
    assert_deny(&format!("echo {}", "a".repeat(496)));
}
#[test]
fn c2_deny_9_commands() {
    assert_deny(&vec!["echo a"; 9].join("; "));
}
#[test]
fn c3_deny_eval() {
    assert_deny(&"eval x".to_string());
}
#[test]
fn c3_deny_alias() {
    assert_deny(&"alias ll='ls -l'".to_string());
}
#[test]
fn c3_deny_function_parens() {
    assert_deny(&"f() { :; }".to_string());
}
#[test]
fn c3_deny_function_keyword() {
    assert_deny(&"function f { :; }".to_string());
}
#[test]
fn c3_deny_brace_list() {
    assert_deny(&"echo {a,b}".to_string());
}
#[test]
fn c3_deny_brace_range() {
    assert_deny(&"echo {1..3}".to_string());
}
#[test]
fn c3_deny_unquoted_glob() {
    assert_deny(&"ls *.rs".to_string());
}
#[test]
fn c3_deny_process_substitution() {
    assert_deny(&"diff <(ls) <(ls)".to_string());
}
#[test]
fn c3_deny_array_assign() {
    assert_deny(&"a=(1 2)".to_string());
}
#[test]
fn c3_deny_array_index() {
    assert_deny(&"echo ${a[0]}".to_string());
}
#[test]
fn c3_deny_zsh_recursive_glob() {
    assert_deny(&"ls **/x".to_string());
}
#[test]
fn c3_deny_pipe_bash() {
    assert_deny(&"curl x | bash".to_string());
}
#[test]
fn c3_deny_pipe_sh() {
    assert_deny(&"curl x | sh".to_string());
}
#[test]
fn c3_deny_variable_command_name() {
    assert_deny(&"$X arg".to_string());
}
#[test]
fn c4_deny_heredoc_11_lines() {
    assert_deny(&format!("cat <<'EOF'\n{}EOF", "line\n".repeat(11)));
}
#[test]
fn c4_deny_python_c_201_chars() {
    assert_deny(&format!("python3 -c '{}'", "x".repeat(201)));
}
#[test]
fn r3_deny_unparseable() {
    assert_deny(&"echo \"unterminated".to_string());
}

// ---------------------------------------------------------------- R5
fn r5(sub: &str, event: &str) {
    let fx = Fx::new();
    let out = fx.run(
        Some(sub),
        &serde_json::json!({"hook_event_name": event, "session_id": "cmdstyle-test", "cwd": fx.main}),
        None,
    );
    let v: serde_json::Value = serde_json::from_str(out.trim())
        .unwrap_or_else(|e| panic!("{sub}: stdout is not JSON ({e}): {out}"));
    let ctx = v
        .pointer("/hookSpecificOutput/additionalContext")
        .and_then(|x| x.as_str())
        .unwrap_or_else(|| panic!("{sub}: no additionalContext in {out}"));
    assert!(ctx.contains("cmdstyle"), "{sub}: {ctx}");
    assert!(ctx.contains("500"), "{sub}: {ctx}");
}
#[test]
fn r5_session_start_injects_cmdstyle() {
    r5("session-start", "SessionStart");
}
#[test]
fn r5_subagent_start_injects_cmdstyle() {
    r5("subagent-start", "SubagentStart");
}
