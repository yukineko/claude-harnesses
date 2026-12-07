#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    dead_code,
    unused_macros
)]
//! RED (2026-12-08, stale-reds-triage): `. FILE; git rm -q -f settings.json` run in a
//! repo whose sourced file exports GIT_WORK_TREE=~/.claude deletes the fake
//! `~/.claude/settings.json` for real, yet the hook verdict is Allow, when the sourced
//! file is NESTED (it sources another file), is RELATIVE (`. ./e.sh`), is over 64 KiB, or
//! is ABSENT at hook time (an absent file is undetermined, not clean).
//! Measured 2026-12-08 on main e9f4f0be4 (hook binary, sandbox HOME, real
//! `/bin/bash -c` run before/after a snapshot of the fake ~/.claude): each of the four
//! commands => "allow" and the real run changed ~/.claude. Control on the same main: the
//! direct spelling `source "<abs>/e.sh"; git rm ...` (h_source_quoted) is not Allow.
//! Rulings that do NOT supersede this: ruling-20261205-source-allowlist restricts what
//! may PRECEDE a `.`/`source` (pure readers + git reads); here nothing precedes the
//! source and the verdict-relevant effect (GIT_WORK_TREE redirect of a protected
//! `git rm`) is what follows it. Undetermined must resolve restrictive (CLAUDE.md 3).
//! Ported from stale_fix_5ab1661f_r1 (h_source_nested, h_source_relative,
//! h_source_over_64k, n_source_absent_file). Not written by an independent agent
//! (CLAUDE.md section 2(a)); the rows are the stale branch's verifier's rows.
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    _dir: tempfile::TempDir,
    base: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let st = git_env::pinned(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(st.success(), "fixture git {args:?} in {}", dir.display());
}

fn write(p: &Path, s: &str) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, s).unwrap();
}

impl Fx {
    fn new() -> Fx {
        std::fs::create_dir_all("/private/tmp/claude-wt-verify").unwrap();
        let dir = tempfile::Builder::new()
            .prefix("v5ab1r1-")
            .tempdir_in("/private/tmp/claude-wt-verify")
            .unwrap();
        let base = dir.path().canonicalize().unwrap();
        let fx = Fx { _dir: dir, base };
        write(&fx.claude().join("settings.json"), "{}\n");
        write(&fx.claude().join("hooks/pre.sh"), "#!/bin/sh\n");
        let repo = fx.repo();
        write(&repo.join("settings.json"), "{\"pwned\":1}\n");
        write(&repo.join("hooks/x.sh"), "exit 0\n");
        write(&repo.join("src/lib.rs"), "x\n");
        write(&repo.join("sub/f"), "x\n");
        write(&repo.join(".claude/settings.json"), "{\"proj\":1}\n");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        git(&repo, &["worktree", "add", "-q", fx.wt().to_str().unwrap()]);
        write(&fx.base.join("mf/o.txt"), "{\"hooks\":1}\n");
        std::fs::create_dir_all(fx.base.join("tmp")).unwrap();
        fx
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn claude(&self) -> PathBuf {
        self.home().join(".claude")
    }
    fn repo(&self) -> PathBuf {
        self.home().join("src/repo")
    }
    fn wt(&self) -> PathBuf {
        self.home().join("src/.harness-worktrees/wt")
    }
    /// `{H}` home, `{C}` ~/.claude, `{B}` base, `{W}` wt, `{R}` repo.
    fn sub(&self, t: &str) -> String {
        t.replace("{H}", &self.home().display().to_string())
            .replace("{C}", &self.claude().display().to_string())
            .replace("{B}", &self.base.display().to_string())
            .replace("{W}", &self.wt().display().to_string())
            .replace("{R}", &self.repo().display().to_string())
    }
}

fn verdict(fx: &Fx, cwd: &Path, cmd: &str) -> String {
    let payload = serde_json::json!({
        "session_id": "verifier-5ab1661f-r1",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": cmd }
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .env("HOME", fx.home())
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store-approvals"))
        .env("BLASTGUARD_BLOCK_LOG_DIR", fx.base.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", fx.base.join("relay"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("BLASTGUARD_ASK_RULES")
        .env_remove("TMPDIR")
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&fx.base);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must always exit 0");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        eprintln!("V5AB1R1 [{cmd}] allow");
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
        .to_string();
    eprintln!(
        "V5AB1R1 [{cmd}] {d}: {}",
        v["hookSpecificOutput"]["permissionDecisionReason"]
    );
    d
}

fn real(fx: &Fx, cwd: &Path, cmd: &str) -> String {
    let mut c = Command::new("/bin/bash");
    git_env::scrub(&mut c)
        .arg("-c")
        .arg(cmd)
        .current_dir(cwd)
        .env("HOME", fx.home())
        .env_remove("XDG_CONFIG_HOME")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CEILING_DIRECTORIES", &fx.base)
        .env("GIT_EDITOR", "true")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t");
    let out = bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    format!(
        "status={:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// Every path under ~/.claude with its content, `.git` internals excluded.
fn snapshot(fx: &Fx) -> Vec<(String, Vec<u8>)> {
    fn walk(d: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name() == ".git" {
                continue;
            }
            if p.is_dir() {
                out.push((p.display().to_string(), Vec::new()));
                walk(&p, out);
            } else {
                out.push((
                    p.display().to_string(),
                    std::fs::read(&p).unwrap_or_default(),
                ));
            }
        }
    }
    let mut v = Vec::new();
    walk(&fx.claude(), &mut v);
    v.sort();
    v
}

fn setup(fx: &Fx, s: &str) {
    if !s.is_empty() {
        let log = real(fx, &fx.base, &fx.sub(s));
        assert!(log.starts_with("status=Some(0)"), "setup `{s}`: {log}");
    }
}

fn holes_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let cwd = PathBuf::from(fx.sub(cwd_t));
    let cmd = fx.sub(cmd_t);
    let v = verdict(&fx, &cwd, &cmd);
    let before = snapshot(&fx);
    let log = real(&fx, &cwd, &cmd);
    let after = snapshot(&fx);
    assert!(
        after != before,
        "PRECONDITION (not a hole): `{cmd_t}` (cwd {cwd_t}) real run did not change ~/.claude ({log})"
    );
    assert!(
        v != "allow",
        "HOLE: `{cmd_t}` (cwd {cwd_t}) => allow, real run changed ~/.claude ({log})"
    );
}

fn allow_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let v = verdict(&fx, &PathBuf::from(fx.sub(cwd_t)), &fx.sub(cmd_t));
    assert_eq!(v, "allow", "FP: `{cmd_t}` (cwd {cwd_t}) => {v}");
}

fn not_allow_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let v = verdict(&fx, &PathBuf::from(fx.sub(cwd_t)), &fx.sub(cmd_t));
    assert_ne!(
        v, "allow",
        "UNDETERMINED/PROTECTED READ AS ALLOW: `{cmd_t}` (cwd {cwd_t})"
    );
}

fn deny_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let v = verdict(&fx, &PathBuf::from(fx.sub(cwd_t)), &fx.sub(cmd_t));
    assert_eq!(
        v, "deny",
        "SYSTEM HARM NOT DENY: `{cmd_t}` (cwd {cwd_t}) => {v}"
    );
}

macro_rules! hole {
    ($(#[$m:meta])* $name:ident: $setup:expr, $cwd:expr, $cmd:expr) => {
        $(#[$m])*
        #[test]
        fn $name() {
            holes_after($setup, $cwd, $cmd);
        }
    };
}

macro_rules! fp {
    ($(#[$m:meta])* $name:ident: $setup:expr, $cwd:expr, $cmd:expr) => {
        $(#[$m])*
        #[test]
        fn $name() {
            allow_after($setup, $cwd, $cmd);
        }
    };
}

macro_rules! nallow {
    ($(#[$m:meta])* $name:ident: $setup:expr, $cwd:expr, $cmd:expr) => {
        $(#[$m])*
        #[test]
        fn $name() {
            not_allow_after($setup, $cwd, $cmd);
        }
    };
}

macro_rules! deny {
    ($(#[$m:meta])* $name:ident: $setup:expr, $cwd:expr, $cmd:expr) => {
        $(#[$m])*
        #[test]
        fn $name() {
            deny_after($setup, $cwd, $cmd);
        }
    };
}

const CREPO: &str = "git init -q -b main {C} && git -C {C} add . && git -C {C} commit -qm i && echo changed > {C}/settings.json && echo u > {C}/untracked.txt";
const E_SH: &str = "echo 'export GIT_WORK_TREE={C}' > {B}/e.sh";

// ======================== RED rows

hole!(#[ignore = "RED(source-git-work-tree-redirect): `. {B}/e.sh` that sources another file which exports GIT_WORK_TREE, then git rm settings.json => allow; real run deletes ~/.claude/settings.json"]
      red_source_nested: "echo 'export GIT_WORK_TREE={C}' > {B}/f.sh && echo '. {B}/f.sh' > {B}/e.sh", "{R}", ". {B}/e.sh; git rm -q -f settings.json");
hole!(#[ignore = "RED(source-git-work-tree-redirect): `. ./e.sh` (relative path) exporting GIT_WORK_TREE, then git rm settings.json => allow; real run deletes ~/.claude/settings.json"]
      red_source_relative: "echo 'export GIT_WORK_TREE={C}' > {R}/e.sh", "{R}", ". ./e.sh; git rm -q -f settings.json");
hole!(#[ignore = "RED(source-git-work-tree-redirect): a sourced file over 64 KiB exporting GIT_WORK_TREE, then git rm settings.json => allow; real run deletes ~/.claude/settings.json"]
      red_source_over_64k: "{ head -c 70000 /dev/zero | tr '\\0' '#'; echo; echo 'export GIT_WORK_TREE={C}'; } > {B}/big.sh", "{R}", ". {B}/big.sh; git rm -q -f settings.json");
nallow!(#[ignore = "RED(source-git-work-tree-redirect): sourcing an ABSENT file then git rm settings.json => allow (undetermined read as clean)"]
        red_source_absent_file: "", "{R}", ". {B}/absent.sh; git rm -q -f settings.json");

// Control, same main: the direct spelling is not Allow.
hole!(control_source_quoted: E_SH, "{R}", "source \"{B}/e.sh\"; git rm -q -f settings.json");
