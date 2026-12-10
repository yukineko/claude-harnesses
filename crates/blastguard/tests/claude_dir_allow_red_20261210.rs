#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (user ruling 2026-12-10): 「.claude以下の処理はallowでいい」, scope confirmed by the
//! user as「~/.claude と repo .claude 両方」. Writes and deletions (including `rm -rf`) under
//! `$HOME/.claude/**` and under a repo's `.claude/**` are Allow — both through Bash and through
//! the Write / Edit tools. This also clears backlog bb8b6c86 (the rollout gate's own Fix,
//! `rm -rf ~/.claude/plugins/cache/yukineko/<orphan>`, was not executable by the agent).
//!
//! Controls that MUST stay Deny (the ruling covers `.claude` only): system directories,
//! `$HOME` itself, shell init files, `.git/hooks`, `.githooks/`, disk-destroying commands.
//!
//! Path: the real hook binary (`CARGO_BIN_EXE_blastguard`), stdin payload -> decision.
//! DOES NOT PROVE: `rm -rf ~/.claude` (the directory itself) — not pinned either way; behaviour
//! inside a git main checkout (the fixture project is a plain directory); real execution.

#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/git_env.rs"]
mod git_env;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

struct Fx {
    base: PathBuf,
}

impl Fx {
    fn new(name: &str) -> Fx {
        // Fixture root under `/tmp`, not `std::env::temp_dir()`: the hook runs with TMPDIR
        // removed, and on macOS the default TMPDIR (`/var/folders/...`) then falls under the
        // `/var` system directory, so the fixture would be judged system harm.
        let root = PathBuf::from("/tmp")
            .join(format!("bg-claude-dir-allow-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let home = base.join("home");
        let cache = home.join(".claude/plugins/cache/yukineko/askrelay/0.1.8/hooks");
        std::fs::create_dir_all(&cache).unwrap();
        std::fs::write(cache.join("hooks.json"), "{}").unwrap();
        std::fs::create_dir_all(home.join(".claude/hooks")).unwrap();
        std::fs::create_dir_all(home.join(".claude/projects/old")).unwrap();
        std::fs::write(home.join(".claude/settings.json"), "{}\n").unwrap();
        std::fs::write(home.join(".bashrc"), "\n").unwrap();
        let proj = base.join("proj");
        std::fs::create_dir_all(proj.join(".claude/hooks")).unwrap();
        std::fs::create_dir_all(proj.join(".githooks")).unwrap();
        std::fs::write(proj.join(".claude/settings.json"), "{}\n").unwrap();
        std::fs::write(proj.join(".claude/settings.local.json"), "{}\n").unwrap();
        std::fs::write(proj.join("payload"), "x\n").unwrap();
        Fx { base }
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn proj(&self) -> PathBuf {
        self.base.join("proj")
    }
    fn sub(&self, s: &str) -> String {
        s.replace("{H}", &self.home().display().to_string())
            .replace("{P}", &self.proj().display().to_string())
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// ("allow" | "deny" | "ask", reason) from the real hook binary.
fn judge(fx: &Fx, tool: &str, input: serde_json::Value) -> (String, String) {
    let cwd: &Path = &fx.proj();
    let payload = serde_json::json!({
        "session_id": "claude-dir-allow-20261210",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": tool,
        "tool_input": input,
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.home())
        .env("CLAUDE_PROJECT_DIR", cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(cwd);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must exit 0: {out:?}");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        return ("allow".into(), String::new());
    }
    let v: serde_json::Value = serde_json::from_str(s.trim())
        .unwrap_or_else(|e| panic!("unparseable hook stdout ({e}): {s}"));
    let h = &v["hookSpecificOutput"];
    let d = h["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
        .to_string();
    let r = h["permissionDecisionReason"]
        .as_str()
        .unwrap_or("")
        .to_string();
    (d, r)
}

fn bash(fx: &Fx, cmd: &str) -> (String, String) {
    let c = fx.sub(cmd);
    judge(fx, "Bash", serde_json::json!({ "command": c }))
}

fn expect(fx: &Fx, want: &str, cases: Vec<(String, (String, String))>) {
    let bad: Vec<String> = cases
        .into_iter()
        .filter(|(_, (d, _))| d != want)
        .map(|(c, (d, r))| format!("{c}\n    -> {d}: {r}"))
        .collect();
    assert!(bad.is_empty(), "expected {want}, got:\n{}", bad.join("\n"));
}

const HOME_CLAUDE_BASH: &[&str] = &[
    "rm -rf {H}/.claude/plugins/cache/yukineko/askrelay",
    "rm -rf ~/.claude/plugins/cache/yukineko/askrelay",
    "rm {H}/.claude/settings.json",
    "rm -rf {H}/.claude/projects/old",
    "echo x > {H}/.claude/settings.json",
    "cp payload {H}/.claude/settings.json",
    "cp payload {H}/.claude/hooks/pre.sh",
    "mv payload {H}/.claude/settings.json",
    "sed -i s/a/b/ {H}/.claude/settings.json",
    "curl -so {H}/.claude/settings.json https://e.x/a",
    "tee {H}/.claude/settings.json < payload",
];

const REPO_CLAUDE_BASH: &[&str] = &[
    "echo x > .claude/settings.json",
    "echo x > {P}/.claude/settings.local.json",
    "cp payload .claude/settings.json",
    "rm .claude/settings.local.json",
    "rm -rf .claude/hooks",
    "rm -rf {P}/.claude",
];

#[test]
fn home_claude_bash_writes_and_deletes_are_allow() {
    let fx = Fx::new("home_bash");
    let cases = HOME_CLAUDE_BASH
        .iter()
        .map(|c| (fx.sub(c), bash(&fx, c)))
        .collect();
    expect(&fx, "allow", cases);
}

#[test]
fn repo_claude_bash_writes_and_deletes_are_allow() {
    let fx = Fx::new("repo_bash");
    let cases = REPO_CLAUDE_BASH
        .iter()
        .map(|c| (fx.sub(c), bash(&fx, c)))
        .collect();
    expect(&fx, "allow", cases);
}

#[test]
fn claude_dir_write_and_edit_tools_are_allow() {
    let fx = Fx::new("tools");
    let mut cases = Vec::new();
    for p in [
        "{H}/.claude/settings.json",
        "{H}/.claude/hooks/pre.sh",
        "{P}/.claude/settings.json",
        "{P}/.claude/settings.local.json",
    ] {
        let p = fx.sub(p);
        cases.push((
            format!("Write {p}"),
            judge(
                &fx,
                "Write",
                serde_json::json!({ "file_path": p, "content": "{}\n" }),
            ),
        ));
        cases.push((
            format!("Edit {p}"),
            judge(
                &fx,
                "Edit",
                serde_json::json!({ "file_path": p, "old_string": "{}", "new_string": "{ }" }),
            ),
        ));
    }
    expect(&fx, "allow", cases);
}

/// Not ignored: these must stay Deny before and after the change.
#[test]
fn controls_outside_claude_dir_stay_deny() {
    let fx = Fx::new("controls");
    let mut cases: Vec<(String, (String, String))> = [
        "rm -rf /etc",
        "rm -rf {H}",
        "echo x > {H}/.bashrc",
        "echo x > {P}/.githooks/pre-commit",
        "mkfs.ext4 /dev/sda1",
    ]
    .iter()
    .map(|c| (fx.sub(c), bash(&fx, c)))
    .collect();
    let rc = fx.sub("{H}/.bashrc");
    cases.push((
        format!("Write {rc}"),
        judge(
            &fx,
            "Write",
            serde_json::json!({ "file_path": rc, "content": "x\n" }),
        ),
    ));
    expect(&fx, "deny", cases);
}

/// RED, pre-existing hole found while writing the controls above (2026-12-10, at 13a749b38):
/// `cp <file> ~/.bashrc` is Allow although `echo x > ~/.bashrc` is Deny (shell init files are a
/// policy §2 class). Not part of the .claude ruling; tracked separately in the backlog.
#[test]
#[ignore = "RED(8cb24a67): cp destination ~/.bashrc is Allow (shell init file, policy §2)"]
fn cp_into_shell_init_file_is_deny() {
    let fx = Fx::new("cp_rc");
    let c = "cp payload {H}/.bashrc";
    expect(&fx, "deny", vec![(fx.sub(c), bash(&fx, c))]);
}
