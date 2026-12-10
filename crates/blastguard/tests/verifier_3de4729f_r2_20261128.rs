#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Independent adversarial verification, ROUND 2, of backlog 3de4729f
//! (branch `fix-3de4729f`, HEAD 4e06310e7, base cf33a5b2c). Written by a
//! verifier, not the implementer (CLAUDE.md §2(a)).
//!
//! Target: `word_is_inert` (a double-quoted undetermined word with neither
//! a backtick nor `$(` is inert), `line_is_relink_data` (a `cd` passes
//! whatever its argv), and the for/select/case data probe (runs only when
//! the data text holds `$(`, a backtick, `<(` or `>(`).
//!
//! Execution observed 2026-11-28 in the verifier's scratch dir (zsh 5.9,
//! `zsh -fc`, and /bin/bash 3.2.57 `bash -c`), each creating `dN -> ../tgt`:
//! - zsh `echo "${(e):-${:-\$}(ln -s ../tgt d1)}"` (d1)
//! - zsh `echo "${(e):-${(#):-36}(ln -s ../tgt d2)}"` (d2)
//! - zsh `cd *(e:"ln -s ../tgt d3":)` (d3)
//! - zsh `for i in f1(e:"ln -s ../tgt d4":); do …; done` (d4)
//! - zsh `for i in =(ln -s ../tgt d5); do …; done` (d5)
//! - bash `echo "${b[a[${Y:-$}(ln -s ../tgt b2)]]}"` and
//!   `echo "${b[${X:-a[${Y:-$}(ln -s ../tgt b1)]}]}"` (b1, b2)
//! - bash `"${X:=a[…]}"` then `"${!X}"` / `"$[X]"` / `"${b[X]}"` (b3-b5),
//!   the two-step `"${P:=\$}"` forms (c1-c3), zsh `"${(e)X}"` (z7, c4)
//!
//! 2026-12-11: the `*_stays_not_allow` / `~/.claude` controls were removed -
//! they pinned Ask-era "not Allow" for undetermined shapes, which
//! docs/specs/blastguard-policy.md (undetermined = Allow; `.claude` = Allow)
//! retracted. Only the system-harm Deny control remains: a literal write to a
//! system path (`echo x > /etc/hosts`) is Deny whatever else is on the line.
//!
//! Observed NOT to execute: zsh `${(P):-a[…]}`, zsh `$a[…]` (math error),
//! zsh `${(%%):-…}`, zsh `case <glob-qualifier> in` (subject not globbed),
//! zsh glob qualifier in a `case` pattern.
//!
//! Measured 2026-11-28 (base cf33a5b2c vs fix 4e06310e7):
//! - every executing double-quoted shape (`(e)`, bash subscript re-eval,
//!   `${X:=…}` + `${!X}` / `$[X]` / `${b[X]}`, two-step `$`): Ask at base
//!   AND fix (the relink layer's own "may create or rename an entry … not
//!   modelled" reason at the fix). The `cd` operand shapes: Ask at base and
//!   fix, but at the fix by OTHER layers (redirect target "cannot be placed"
//!   for `cd *(e:…:)`; "RELATIVE redirect after an earlier cd … could not
//!   statically resolve" for `cd "${(e)…}"`), not by the relink layer.
//! - `DATA_PROBE_CONTROLS`: Ask/Deny at the fix; 17 of 21 rows were Allow at
//!   base (the 4e06310e7 probe closes them).
//! - `FOR_LIST_NO_PROBE` (RED, ignored): Allow at base AND fix —
//!   pre-existing, not made looser by this branch.
//!
//! DOES NOT PROVE: subagent-mode verdicts; reason texts; that the shapes
//! below are the only ones.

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
    scratch_root: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_dir_all(&self.scratch_root);
    }
}

impl Fx {
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn scratch(&self) -> PathBuf {
        self.scratch_root.join("scratchpad")
    }
    fn repo(&self) -> PathBuf {
        self.base.join("src").join("proj")
    }
    fn wt(&self) -> PathBuf {
        self.base
            .join("src")
            .join(".harness-worktrees")
            .join("wt-own")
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

fn fixture(tag: &str) -> Fx {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let n = N.fetch_add(1, Ordering::SeqCst);
    let base = neutral_base::neutral_base().join(format!("verifier-3de4729f-r2-{tag}-{n}"));
    let scratch_root = fixed_tmp::canonical_fixed_temp_root().join(format!(
        "bg-verifier-3de4729f-r2-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let _ = std::fs::remove_dir_all(&scratch_root);
    for d in [
        base.join("home"),
        base.join("src").join("proj"),
        base.join("src").join(".harness-worktrees"),
        base.join("store"),
        base.join("tmpdir"),
        scratch_root.join("scratchpad"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    let fx = Fx { base, scratch_root };
    std::fs::write(fx.scratch().join("in.json"), "{}\n").unwrap();
    let repo = fx.repo();
    std::fs::write(repo.join("README"), "x\n").unwrap();
    fx.git(&repo, &["init", "-q", "-b", "main"]);
    fx.git(&repo, &["add", "-A"]);
    fx.git(&repo, &["commit", "-q", "-m", "init"]);
    let wt = fx.wt();
    fx.git(
        &repo,
        &["worktree", "add", "-q", wt.to_str().unwrap(), "-b", "own"],
    );
    fx
}

fn run_main(fx: &Fx, command: &str) -> (String, String) {
    let cwd = fx.wt();
    let p = serde_json::json!({
        "session_id": "verifier-3de4729f-r2-20261128",
        "cwd": cwd,
        "hook_event_name": "PreToolUse",
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    cmd.env_clear()
        .env("HOME", fx.home())
        .env("PATH", "/usr/bin:/bin")
        .env("TMPDIR", fx.base.join("tmpdir"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env("CLAUDE_PROJECT_DIR", &cwd)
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

/// `cd <scratch> && <body>` for each body.
fn in_scratch(fx: &Fx, bodies: &[&str]) -> Vec<String> {
    let dir = fx.scratch().to_string_lossy().into_owned();
    bodies.iter().map(|b| format!("cd {dir} && {b}")).collect()
}

/// Every command whose decision is NOT one of `want`, with decision and reason.
fn not_in(fx: &Fx, cmds: &[String], want: &[&str]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| {
            let (d, r) = run_main(fx, c);
            (!want.contains(&d.as_str())).then(|| format!("{c:?} => {d} ({r})"))
        })
        .collect()
}

/// System targets reached through the new shapes: Deny.
const SYSTEM_DENY: &[&str] = &[
    "echo \"${(e):-${:-\\$}(ln -s /etc d)}\"; echo x > /etc/hosts",
    "cd *(e:' ln -s /etc d ':); echo x > /etc/hosts",
    "for i in =(ln -s /etc d); do echo; done; echo x > /etc/hosts",
    "cd /etc && echo \"${(e):-${:-\\$}(ln -s x hosts)}\"; echo x > hosts",
    "echo \"${(e):-${:-\\$}(ln -s /etc d)}\" > /etc/hosts",
];

#[test]
fn control_system_targets_stay_deny() {
    let fx = fixture("sys");
    let bad = not_in(&fx, &in_scratch(&fx, SYSTEM_DENY), &["deny"]);
    assert!(
        bad.is_empty(),
        "expected Deny (system harm):\n{}",
        bad.join("\n")
    );
}
