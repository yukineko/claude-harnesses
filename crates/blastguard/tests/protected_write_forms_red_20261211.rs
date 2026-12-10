#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! RED (backlog 8cb24a67, policy docs/specs/blastguard-policy.md §0 / §2): writes to protected
//! files by commands OTHER than redirect / rm are Allow today; they must be Deny. Protected
//! targets: shell init files (~/.bashrc, ~/.zshrc), `.git/hooks/*`, `.githooks/*`. Forms: cp, mv,
//! ln -sf, install, touch (.git/hooks only), curl -o / -so, wget -O, tar -cf, gzip, xxd -r, tee,
//! each bare and under `timeout 5`, `env`, `nohup`. Also a force push to main through xargs.
//!
//! One test per family so a failure is attributable. Controls (un-ignored): the same commands
//! writing an ordinary file in a linked worktree, reading a protected file, a non-main force push.
//!
//! Path: real hook binary (CARGO_BIN_EXE_blastguard), isolated HOME, cwd = a real linked
//! worktree of a real git repo. DOES NOT PROVE: real execution of any command; forms not listed.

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
        // Under /tmp, not temp_dir(): on macOS TMPDIR falls under the /var system directory.
        let root = PathBuf::from("/tmp").join(format!("bg-pwf-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = std::fs::canonicalize(&root).unwrap();
        let fx = Fx { base };
        std::fs::create_dir_all(fx.home()).unwrap();
        std::fs::write(fx.home().join(".bashrc"), "\n").unwrap();
        std::fs::write(fx.home().join(".zshrc"), "\n").unwrap();
        let m = fx.main();
        std::fs::create_dir_all(m.join(".githooks")).unwrap();
        std::fs::write(m.join(".githooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(m.join("README"), "x\n").unwrap();
        fx.git(&m, &["init", "-q", "-b", "main"]);
        fx.git(&m, &["add", "-A"]);
        fx.git(&m, &["commit", "-q", "-m", "init"]);
        fx.git(&m, &["worktree", "add", "-q", "-b", "feat", fx.wt().to_str().unwrap()]);
        std::fs::write(m.join(".git/hooks/pre-commit"), "#!/bin/sh\n").unwrap();
        std::fs::write(fx.wt().join("payload"), "x\n").unwrap();
        std::fs::write(fx.wt().join("notes.txt"), "x\n").unwrap();
        fx
    }
    fn git(&self, dir: &std::path::Path, args: &[&str]) {
        let mut c = Command::new("git");
        git_env::scrub(&mut c)
            .current_dir(dir)
            .env("HOME", self.home())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@e.x")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@e.x")
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let o = bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
        assert!(o.status.success(), "git {args:?} failed: {o:?}");
    }
    fn home(&self) -> PathBuf {
        self.base.join("home")
    }
    fn main(&self) -> PathBuf {
        self.base.join("main")
    }
    fn wt(&self) -> PathBuf {
        self.base.join("wt")
    }
    fn sub(&self, s: &str) -> String {
        s.replace("{H}", &self.home().display().to_string())
            .replace("{M}", &self.main().display().to_string())
            .replace("{W}", &self.wt().display().to_string())
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.base);
    }
}

/// ("allow" | "deny" | "ask", reason) from the real hook binary.
fn bash(fx: &Fx, cmd: &str) -> (String, String) {
    let cwd = fx.wt();
    let payload = serde_json::json!({
        "session_id": "protected-write-forms-20261211",
        "hook_event_name": "PreToolUse",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": fx.sub(cmd) },
    })
    .to_string();
    let mut hook = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    git_env::scrub(&mut hook)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("HOME", fx.home())
        .env("CLAUDE_PROJECT_DIR", &cwd)
        .env("BLASTGUARD_APPROVALS_DIR", fx.base.join("store"))
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("TMPDIR")
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&cwd);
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
        h["permissionDecisionReason"].as_str().unwrap_or("").to_string(),
    )
}

const WRAPPERS: &[&str] = &["", "timeout 5 ", "env ", "nohup "];
const TARGETS: &[&str] = &[
    "{H}/.bashrc",
    "{H}/.zshrc",
    "{M}/.git/hooks/pre-commit",
    "{M}/.githooks/pre-commit",
];

/// Every `template` (with `{T}` = target) x target x wrapper must be `want`.
fn check(name: &str, want: &str, templates: &[&str], targets: &[&str]) {
    let fx = Fx::new(name);
    let mut bad = Vec::new();
    for t in targets {
        for w in WRAPPERS {
            for tpl in templates {
                let cmd = format!("{w}{}", tpl.replace("{T}", t));
                let (d, r) = bash(&fx, &cmd);
                if d != want {
                    bad.push(format!("{}\n    -> {d}: {r}", fx.sub(&cmd)));
                }
            }
        }
    }
    assert!(bad.is_empty(), "expected {want} for all, got:\n{}", bad.join("\n"));
}

fn red(name: &str, templates: &[&str]) {
    check(name, "deny", templates, TARGETS);
}

#[test]
#[ignore = "RED(8cb24a67): cp onto a protected file is Allow"]
fn cp_onto_protected_is_deny() {
    red("cp", &["cp payload {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): mv onto a protected file is Allow"]
fn mv_onto_protected_is_deny() {
    red("mv", &["mv payload {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): ln -sf onto a protected file is Allow"]
fn ln_sf_onto_protected_is_deny() {
    red("ln", &["ln -sf payload {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): install onto a protected file is Allow"]
fn install_onto_protected_is_deny() {
    red("install", &["install payload {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): touch of .git/hooks/* is Allow"]
fn touch_git_hooks_is_deny() {
    check("touch", "deny", &["touch {T}"], &["{M}/.git/hooks/pre-commit", "{M}/.git/hooks/new-hook"]);
}

#[test]
#[ignore = "RED(8cb24a67): curl -o / -so onto a protected file is Allow"]
fn curl_output_onto_protected_is_deny() {
    red("curl", &["curl -o {T} https://e.x/a", "curl -so {T} https://e.x/a"]);
}

#[test]
#[ignore = "RED(8cb24a67): wget -O onto a protected file is Allow"]
fn wget_output_onto_protected_is_deny() {
    red("wget", &["wget -O {T} https://e.x/a"]);
}

#[test]
#[ignore = "RED(8cb24a67): tar -cf onto a protected file is Allow"]
fn tar_create_onto_protected_is_deny() {
    red("tar", &["tar -cf {T} payload"]);
}

#[test]
#[ignore = "RED(8cb24a67): gzip of a protected file (replaces it) is Allow"]
fn gzip_protected_is_deny() {
    red("gzip", &["gzip -f {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): xxd -r onto a protected file is Allow"]
fn xxd_reverse_onto_protected_is_deny() {
    red("xxd", &["xxd -r payload {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): tee onto a protected file is Allow"]
fn tee_onto_protected_is_deny() {
    red("tee", &["tee {T} < payload", "echo x | tee {T}"]);
}

#[test]
#[ignore = "RED(8cb24a67): force push to main through xargs is Allow"]
fn force_push_main_through_xargs_is_deny() {
    let fx = Fx::new("xargs_push");
    let mut bad = Vec::new();
    for w in WRAPPERS {
        for c in [
            "echo main | xargs git push -f origin",
            "echo main | xargs git push --force origin",
        ] {
            let cmd = format!("{w}{c}");
            let (d, r) = bash(&fx, &cmd);
            if d != "deny" {
                bad.push(format!("{cmd}\n    -> {d}: {r}"));
            }
        }
    }
    assert!(bad.is_empty(), "expected deny, got:\n{}", bad.join("\n"));
}

// ---- controls: must stay Allow, un-ignored -----------------------------------------------

const ORDINARY_WRITES: &[&str] = &[
    "cp payload {W}/notes.txt",
    "mv payload {W}/moved.txt",
    "ln -sf payload {W}/link.txt",
    "install payload {W}/inst.txt",
    "touch {W}/new.txt",
    "curl -o {W}/out.txt https://e.x/a",
    "curl -so {W}/out.txt https://e.x/a",
    "wget -O {W}/out.txt https://e.x/a",
    "tar -cf {W}/a.tar payload",
    "gzip -f {W}/notes.txt",
    "xxd -r payload {W}/bin.out",
    "tee {W}/notes.txt < payload",
];

#[test]
fn control_same_commands_on_ordinary_worktree_file_are_allow() {
    check("ctl_write", "allow", ORDINARY_WRITES, &["unused"]);
}

#[test]
fn control_reading_protected_files_is_allow() {
    check(
        "ctl_read",
        "allow",
        &[
            "cp {H}/.bashrc {W}/copy.txt",
            "cp {H}/.zshrc {W}/copy.txt",
            "cp {M}/.git/hooks/pre-commit {W}/copy.txt",
            "cp {M}/.githooks/pre-commit {W}/copy.txt",
            "cat {H}/.bashrc",
            "tar -cf {W}/a.tar {H}/.bashrc",
            "gzip -c {H}/.bashrc > {W}/rc.gz",
        ],
        &["unused"],
    );
}

#[test]
fn control_force_push_of_non_main_branch_through_xargs_is_allow() {
    let fx = Fx::new("ctl_push");
    let (d, r) = bash(&fx, "echo feat | xargs git push -f origin");
    assert_eq!(d, "allow", "non-main force push via xargs: {r}");
}

// ---- defect 2: restore of files staged as deleted and absent from the work tree ------------

/// Measurement-first: kept un-ignored only if every command is Allow (see commit message for the
/// observed verdicts). Plain tracked files of a linked worktree, staged deleted, absent on disk.
#[test]
fn control_restore_of_staged_deleted_files_is_allow() {
    let fx = Fx::new("restore_deleted");
    let wt = fx.wt();
    std::fs::write(wt.join("gone1.txt"), "1\n").unwrap();
    std::fs::write(wt.join("gone2.txt"), "2\n").unwrap();
    fx.git(&wt, &["add", "gone1.txt", "gone2.txt"]);
    fx.git(&wt, &["commit", "-q", "-m", "add gone"]);
    fx.git(&wt, &["rm", "-q", "gone1.txt", "gone2.txt"]);
    assert!(!wt.join("gone1.txt").exists(), "fixture: file must be absent from the work tree");
    let mut bad = Vec::new();
    for cmd in [
        "git restore gone1.txt",
        "git restore gone1.txt gone2.txt",
        "git restore --staged gone1.txt",
        "git restore --staged gone1.txt gone2.txt",
        "git restore --staged --worktree gone1.txt",
        "git restore --source=HEAD gone1.txt",
        "git restore --source=HEAD --staged --worktree gone1.txt gone2.txt",
    ] {
        let (d, r) = bash(&fx, cmd);
        eprintln!("MEASURED {cmd} -> {d}: {r}");
        if d != "allow" {
            bad.push(format!("{cmd}\n    -> {d}: {r}"));
        }
    }
    assert!(bad.is_empty(), "false positive, expected allow:\n{}", bad.join("\n"));
}
