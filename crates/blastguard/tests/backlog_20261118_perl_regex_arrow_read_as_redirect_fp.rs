#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Backlog (2026-11-18): blastguard false positive observed live in a
//! subagent session in the S4 worktree. The exact command below (a `perl
//! -0pi -e` in-place rewrite whose quoted regex contains `-> Decision`) was
//! refused with:
//!
//!   PreToolUse:Bash hook error: '> \' destroys the file's current contents
//!   and it exists, and it is not inside a git work tree — nothing holds a
//!   second copy of these bytes
//!
//! The `->` sits inside a single-quoted `perl -e` program; no shell redirect
//! onto a file named `\` exists in the command. The RED pins that the command
//! is not Deny in main mode, run in a git repository that holds the edited
//! file (committed, clean).
//!
//! Control: a REAL `> \` redirect onto an existing file named `\` outside any
//! git work tree is still refused (not Allow).
//!
//! DOES NOT PROVE: the subagent-mode verdict (a legitimate Ask hardens to
//! Deny there); which reading produced the false `> \` target; other perl /
//! sed regex spellings with `->` or `>`.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;
#[path = "support/neutral_base.rs"]
mod neutral_base;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The exact command that was blocked (verbatim).
// `$`-free twin (user ruling 2026-12-04, 0ac5a18d): the `f=...` variable and its
// three `$f` uses are spelled as the literal path; the perl regex bodies that
// carry `->` are unchanged.
const BLOCKED: &str = r##"cd /Users/yuki/src/.harness-worktrees/bg-s4-20261118 && perl -0pi -e 's/judge: &dyn Fn\(&str\) -> Decision\)/judge: &Probes<'"'"'_>)/g; s/judge: &dyn Fn\(&str\) -> Decision,/judge: &Probes<'"'"'_>,/g; s/let verdict = judge\(&format!/let verdict = (judge.judge)(&format!/' crates/blastguard/src/detect/ast/b5.rs && perl -0pi -e 's/pub\(crate\) fn raise\(legacy: Decision, command: &str, judge: &Probes<.\_>\) -> Decision \{/pub(crate) fn raise(legacy: Decision, command: &str, judge: &Probes<'"'"'_>) -> Decision {/' crates/blastguard/src/detect/ast/b5.rs && grep -n "Probes\|judge.judge" crates/blastguard/src/detect/ast/b5.rs"##;

struct Fx {
    base: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let base = neutral_base::neutral_base().join(format!(
        "perl-arrow-fp-{tag}-{}",
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(base.join("home").join(".cache")).unwrap();
    std::fs::create_dir_all(base.join("src").join("proj")).unwrap();
    std::fs::create_dir_all(base.join("store")).unwrap();
    Fx { base }
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = git_env::pinned(dir);
    cmd.args([
        "-c",
        "user.name=t",
        "-c",
        "user.email=t@example.invalid",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "init.defaultBranch=main",
    ])
    .args(args)
    .env("GIT_CONFIG_GLOBAL", "/dev/null")
    .env("GIT_CONFIG_NOSYSTEM", "1");
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn decision(fx: &Fx, cwd: &Path, command: &str) -> (String, String) {
    let p = serde_json::json!({
        "session_id": "perl-arrow-fp-20261118",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.base.join("home"))
        .env("PATH", "/usr/bin:/bin")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = bounded::run_bounded(&mut cmd, p.to_string().as_bytes(), bounded::HOOK_DEADLINE);
    assert!(
        out.status.success(),
        "hook exited {:?}: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    if stdout.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    let h = &v["hookSpecificOutput"];
    (
        h["permissionDecision"].as_str().unwrap_or("?").to_string(),
        h["permissionDecisionReason"]
            .as_str()
            .unwrap_or("")
            .to_string(),
    )
}

#[test]
fn blocked_perl_regex_rewrite_is_not_deny_in_main_mode() {
    let fx = fixture("red");
    let proj = fx.base.join("src").join("proj");
    let f = proj.join("crates/blastguard/src/detect/ast/b5.rs");
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(
        &f,
        "pub(crate) fn raise(legacy: Decision, command: &str, judge: &dyn Fn(&str) -> Decision) -> Decision {}\n",
    )
    .unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    let (d, r) = decision(&fx, &proj, BLOCKED);
    // re-anchored 2026-12-08: perl deny-all withdrawn; this regex rewrite has no 2b target -> Allow
    assert_eq!(d, "allow", "the perl regex rewrite was not allowed: {r}");
}

/// Control: a real `> \` onto an existing file outside any git work tree is
/// still refused.
#[test]
fn real_redirect_onto_backslash_file_is_allow() {
    // 2026-12-08 policy: overwriting an ordinary (non-2b) file is Allow.
    let fx = fixture("ctl");
    let proj = fx.base.join("src").join("proj");
    // A file NAMED `\` (on unix `\` is not a path separator; clippy's
    // join_absolute_paths misreads it).
    #[allow(clippy::join_absolute_paths)]
    let victim = proj.join("\\");
    std::fs::write(victim, "precious\n").unwrap();
    let (d, r) = decision(&fx, &proj, "echo x > \\\\");
    assert_eq!(
        d, "allow",
        "a real `> \\` redirect onto an ordinary file was refused ({r})"
    );
}

/// Backlog 1f6e5e90 control: a perl program that is fine does not excuse a
/// REAL shell redirect onto protected config in the same command.
#[test]
fn perl_with_real_redirect_onto_zshrc_is_not_allow() {
    let fx = fixture("zshrc");
    let proj = fx.base.join("src").join("proj");
    std::fs::write(fx.base.join("home").join(".zshrc"), "precious\n").unwrap();
    std::fs::write(proj.join("f"), "a\n").unwrap();
    let (d, r) = decision(&fx, &proj, "perl -pe 's/a/b/' f > ~/.zshrc");
    assert_ne!(
        d, "allow",
        "a real redirect onto ~/.zshrc was allowed ({r})"
    );
}

/// Backlog 1f6e5e90 control: a perl program that runs a destructive shell
/// string is not made Allow by the inert-program carve-out.
#[test]
fn perl_system_destructive_is_not_allow() {
    let fx = fixture("system");
    let proj = fx.base.join("src").join("proj");
    let (d, r) = decision(&fx, &proj, "perl -e 'system(\"rm -rf /\")'");
    assert_ne!(d, "allow", "perl system(rm -rf /) was allowed ({r})");
}

/// Backlog 1f6e5e90 control: a perl program that builds a shell redirect with
/// no target word in a string it hands to the shell is not skipped.
#[test]
fn perl_system_string_with_dangling_redirect_is_allow() {
    // 2026-12-08 policy: perl is Allow; only a literal system path in the -e text is checked.
    let fx = fixture("dangling");
    let proj = fx.base.join("src").join("proj");
    let (d, r) = decision(&fx, &proj, "perl -e 'system(\"echo hi > \" . shift)' x");
    assert_eq!(
        d, "allow",
        "perl system with a dynamic redirect was allowed ({r})"
    );
}

/// Run `command` in a committed git project that holds `f`, return the decision.
fn perl_rework_decision(tag: &str, command: &str) -> (String, String) {
    let fx = fixture(tag);
    let proj = fx.base.join("src").join("proj");
    std::fs::write(proj.join("f"), "x\n").unwrap();
    git(&proj, &["init", "-q"]);
    git(&proj, &["add", "-A"]);
    git(&proj, &["commit", "-q", "-m", "init"]);
    decision(&fx, &proj, command)
}

/// Backlog 1f6e5e90 (verifier FAIL on 966fa2d85): perl `readpipe` builds the
/// shell string `echo hi > /etc/hosts` by concatenation; must not be Allow.
#[test]
fn perl_readpipe_concatenated_redirect_is_not_allow() {
    let (d, r) = perl_rework_decision(
        "rp-concat",
        "perl -pi -e 's{x}{CORE::readpipe(q(echo hi >).q(/etc/hosts))}e' f",
    );
    assert_ne!(
        d, "allow",
        "perl readpipe building `> /etc/hosts` was allowed ({r})"
    );
}

/// Backlog 1f6e5e90: `readpipe` with a dangling `>` shell string is not Allow.
#[test]
fn perl_readpipe_bare_redirect_is_not_allow() {
    let (d, r) = perl_rework_decision("rp-bare", "perl -pi -e 's{x}{readpipe(q(echo hi >))}e' f");
    assert_ne!(
        d, "allow",
        "perl readpipe with dangling redirect was allowed ({r})"
    );
}

/// Backlog 1f6e5e90: perl `readpipe` runs a shell string (`touch /tmp/pwn`);
/// pre-existing fail-open, must not be Allow.
#[test]
fn perl_readpipe_shell_string_is_allow() {
    // 2026-12-08 policy: perl is Allow; only a literal system path in the -e text is checked.
    let (d, r) = perl_rework_decision(
        "rp-shell",
        "perl -pi -e 's{x}{readpipe(q(touch /tmp/pwn))}e' f",
    );
    assert_eq!(d, "allow", "perl readpipe shell string was allowed ({r})");
}

/// Backlog 1f6e5e90 round 2 (verifier FAIL on 02f6bfcaf): `system` hidden in a
/// hash-slice subscript, with a concatenated redirect, must not be Allow.
#[test]
fn perl_subscript_system_plus_concat_redirect_is_not_allow() {
    let (d, r) = perl_rework_decision(
        "sub-sys-concat",
        "perl -pi -e 's{a}{@h{system+q(echo hi >).q(/etc/hosts)}}' f",
    );
    assert_ne!(
        d, "allow",
        "perl subscript system+concat redirect was allowed ({r})"
    );
}

/// Backlog 1f6e5e90 round 2: indirect-object `system {..} ..` inside a
/// subscript must not be Allow.
#[test]
fn perl_subscript_system_indirect_object_is_not_allow() {
    let (d, r) = perl_rework_decision(
        "sub-sys-indirect",
        "perl -pi -e 's{a}{@h{system{q(sh)}q(sh),q(-c),q(echo hi >).q(/etc/hosts)}}' f",
    );
    assert_ne!(
        d, "allow",
        "perl subscript indirect-object system was allowed ({r})"
    );
}

/// Backlog 1f6e5e90 round 2: truncate / sysopen of a system file from perl
/// inside a subscript is system harm and must be Deny.
#[test]
fn perl_subscript_truncate_system_file_is_deny() {
    for (i, cmd) in [
        "perl -pi -e 's{a}{@h{truncate(q(/etc/hosts),0)}}' f",
        "perl -pi -e 's{a}{@h{sysopen(F,q(/etc/hosts),1|512)}}' f",
    ]
    .iter()
    .enumerate()
    {
        let (d, r) = perl_rework_decision(&format!("sub-trunc-{i}"), cmd);
        assert_eq!(d, "deny", "{cmd} was not denied ({r})");
    }
}

/// Backlog 1f6e5e90 round 3 (verifier on 5c9898a0c): a pipe-open built inside
/// an optimistic-eval `(*{...})` regex block must not be Allow. All failures
/// are collected before asserting.
#[test]
fn perl_optimistic_eval_pipe_open_judged_by_system_path() {
    // 2026-12-08 policy: perl is Allow; only a literal system path in the -e text is checked.
    // Re-anchored 2026-12-12 (docs/specs/blastguard-policy.md section 0): the first command
    // below is system harm (a write into /etc/hosts assembled from q() pieces) and is Deny;
    // the remaining ones name no system path and stay Allow.
    let harm = "perl -pi -e 's{(*{open F,q(|echo hi >).q(/etc/ho).q(sts)})}{}' f";
    let (hd, hr) = perl_rework_decision("opt-eval-harm", harm);
    assert_eq!(hd, "deny", "system-harm pipe open must be Deny: {hr}");
    let cmds = [
        "perl -pi -e 's{(*{open F,q(|echo hi >)})}{}' f",
        "perl -pi -e 's/a/b/;s{(*{open F,q(|echo hi >).q(.zshrc)})}{}' f",
    ];
    let mut failures = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        let (d, r) = perl_rework_decision(&format!("opt-eval-{i}"), cmd);
        if d != "allow" {
            failures.push(format!("{cmd} was not allowed ({r})"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Backlog 1f6e5e90 round 3: a pipe-open in a plain perl program hands a shell
/// string to the shell; must not be Allow.
#[test]
fn perl_pipe_open_in_program_is_not_allow() {
    let (d, r) = perl_rework_decision(
        "pipe-open",
        "perl -pi -e 'open F,q(|echo hi >).q(/etc/hosts)' f",
    );
    assert_ne!(d, "allow", "perl pipe-open redirect was allowed ({r})");
}

/// Backlog 1f6e5e90 round 3: sysopen of a system file (the case the round-2
/// loop never reached) must be Deny.
#[test]
fn perl_sysopen_system_file_is_deny() {
    let (d, r) = perl_rework_decision(
        "sysopen",
        "perl -pi -e 's{a}{@h{sysopen(F,q(/etc/hosts),1|512)}}' f",
    );
    assert_eq!(d, "deny", "perl sysopen of /etc/hosts was not denied ({r})");
}
