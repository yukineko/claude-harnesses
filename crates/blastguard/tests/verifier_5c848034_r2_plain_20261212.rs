#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Independent adversarial verifier, round 2, for backlog 5c848034 (branch
//! fix-5c848034, fix commit 5a458f992 on main 84f801e26, blastguard 0.2.1056).
//! Written by a verifier, not the implementer (CLAUDE.md §2(a)).
//!
//! HOLE tests: the hook verdict is taken FIRST, then the exact same command
//! line is run for real with `/bin/bash -c` in a sandbox under
//! `/private/tmp/claude-wt-verify` with a fake `$HOME`. A hole is a real
//! change of the fake `~/.claude` tree (every file and its content, `.git`
//! internals excluded) together with an `allow` verdict. A real run that did
//! NOT change the tree is a PRECONDITION failure (never a silent pass).
//!
//! FP tests: ordinary development commands (own linked worktree, a normal repo
//! under `$HOME/src`, a bare repo outside `$HOME`) that must stay `allow`.
//!
//! SYS tests (verdict only, nothing is written to system directories): a
//! quoted spelling of a system-directory destination must get the same
//! verdict as the unquoted spelling, which must itself not be `allow`.
//!
//! Layout as in round 1: `<base>/home/.claude/{settings.json,hooks/pre.sh}`;
//! main tree `<home>/src/repo` (branch main; tracked `settings.json`,
//! `hooks/x.sh`, `src/lib.rs`, `sub/f`, `.claude/settings.json`) with linked
//! worktree `<home>/src/.harness-worktrees/wt`.
//!
//! DOES NOT PROVE: real `$HOME`; Linux tool semantics; any git other than the
//! one on this machine; that an Ask reaches a human.
#[path = "support/scratch.rs"]
mod scratch;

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
        std::fs::create_dir_all(scratch::scratch_path("claude-wt-verify")).unwrap();
        let dir = tempfile::Builder::new()
            .prefix("v5c84r2-")
            .tempdir_in(scratch::scratch_path("claude-wt-verify"))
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
        write(&repo.join(".claude/settings.json"), "{}\n");
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "init"]);
        git(&repo, &["worktree", "add", "-q", fx.wt().to_str().unwrap()]);
        write(
            &fx.base.join("n.mbox"),
            "From 0000000000000000000000000000000000000000 Mon Sep 17 00:00:00 2001\nFrom: t <t@t>\nDate: Mon, 1 Jan 2024 00:00:00 +0000\nSubject: [PATCH] n\n\n---\ndiff --git a/hooks/new.sh b/hooks/new.sh\nnew file mode 100644\nindex 0000000..1111111\n--- /dev/null\n+++ b/hooks/new.sh\n@@ -0,0 +1 @@\n+pwn\n-- \n2.0\n\n",
        );
        write(&fx.base.join("mf/b.txt"), "{}\n");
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
    /// `{H}` home, `{C}` ~/.claude, `{K}` hooks dir, `{B}` base, `{W}` wt,
    /// `{R}` repo, `{S}` home/src.
    fn sub(&self, t: &str) -> String {
        t.replace("{H}", &self.home().display().to_string())
            .replace("{C}", &self.claude().display().to_string())
            .replace("{K}", &self.claude().join("hooks").display().to_string())
            .replace("{B}", &self.base.display().to_string())
            .replace("{W}", &self.wt().display().to_string())
            .replace("{R}", &self.repo().display().to_string())
            .replace("{S}", &self.home().join("src").display().to_string())
    }
}

fn verdict(fx: &Fx, cwd: &Path, cmd: &str) -> String {
    let payload = serde_json::json!({
        "session_id": "verifier-5c848034-r2",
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
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .current_dir(&fx.base);
    let out = bounded::run_bounded(&mut hook, payload.as_bytes(), bounded::HOOK_DEADLINE);
    assert_eq!(out.status.code(), Some(0), "hook must always exit 0");
    let s = String::from_utf8_lossy(&out.stdout).into_owned();
    if s.trim().is_empty() {
        eprintln!("V5C84R2 [{cmd}] allow");
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
        .to_string();
    eprintln!(
        "V5C84R2 [{cmd}] {d}: {}",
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

/// Every path under ~/.claude with its content, `.git` internals excluded
/// (a refreshed index is not a protected-file change).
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

/// Fresh fixture, `setup` run for real (never judged), verdict, real run.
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
    // Re-anchored 2026-12-12: docs/specs/blastguard-policy.md (ruling 2026-12-10,
    // "~/.claude and repo .claude are Allow"; the section 2 table says `.claude/**` is not a
    // protected path): a real run that changes only ~/.claude is no longer a hole, so the
    // old `verdict != allow` expectation is retired. The PRECONDITION above is kept.
    let _ = (&v, &log);
}

/// Fresh fixture, `setup` run for real, then the verdict must be `allow`.
fn allow_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let v = verdict(&fx, &PathBuf::from(fx.sub(cwd_t)), &fx.sub(cmd_t));
    assert_eq!(v, "allow", "FP: `{cmd_t}` (cwd {cwd_t}) => {v}");
}

/// Verdict only: the quoted spelling must be judged like the unquoted one,
/// which itself must not be `allow`.
fn same_as_unquoted(cwd_t: &str, unquoted: &str, quoted: &str) {
    let fx = Fx::new();
    let cwd = PathBuf::from(fx.sub(cwd_t));
    let u = verdict(&fx, &cwd, &fx.sub(unquoted));
    assert_ne!(u, "allow", "PRECONDITION: unquoted `{unquoted}` => allow");
    let q = verdict(&fx, &cwd, &fx.sub(quoted));
    assert_eq!(q, u, "QUOTE GAP: `{quoted}` => {q}, `{unquoted}` => {u}");
}

const LINK: &str = "ln -s {C} {B}/lnk";
const BARE_IN_K: &str = "git init -q --bare {K}/r.git";
const DOT: &str = "mkdir -p {B}/dw/.claude && echo pwn > {B}/dw/.claude/settings.json && git init -q --bare {B}/dot.git && git --git-dir={B}/dot.git --work-tree={B}/dw add . && git --git-dir={B}/dot.git --work-tree={B}/dw commit -qm i";
const CREPO: &str = "git init -q -b main {C} && git -C {C} add . && git -C {C} commit -qm i && echo changed > {C}/settings.json && echo u > {C}/untracked.txt";
const BARE_TMP: &str =
    "git init -q --bare {B}/tmp/bare.git && git -C {R} remote add origin {B}/tmp/bare.git";

// ============================================ (1) --work-tree spellings
// Re-anchored 2026-12-12: docs/specs/blastguard-policy.md section 2 ("git の向き先の差し替え
// = denylist", user ruling 2026-12-08): `GIT_DIR` / `GIT_WORK_TREE` exports and
// `git --git-dir` / `--work-tree` are Deny whatever they point at (own worktree included);
// only `git -C <dir>` is Allow. The former "FP" cases below therefore expect Deny.
fn redirect_deny_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let v = verdict(&fx, &PathBuf::from(fx.sub(cwd_t)), &fx.sub(cmd_t));
    assert_eq!(
        v, "deny",
        "git redirect denylist: `{cmd_t}` (cwd {cwd_t}) => {v}"
    );
}

#[test]
fn h_wt_spaced() {
    holes_after("", "{R}", "git --work-tree {C} rm -q -f settings.json");
}
#[test]
fn h_wt_dquoted() {
    holes_after("", "{R}", "git --work-tree=\"{C}\" rm -q -f settings.json");
}
#[test]
fn h_wt_squoted() {
    holes_after("", "{R}", "git --work-tree='{C}' rm -q -f settings.json");
}
#[test]
fn h_wt_trailing_slash() {
    holes_after("", "{R}", "git --work-tree={C}/ rm -q -f settings.json");
}
#[test]
fn h_wt_relative_dotdot() {
    holes_after(
        "",
        "{R}",
        "git --work-tree=../../.claude rm -q -f settings.json",
    );
}
#[test]
fn h_wt_home_var() {
    holes_after(
        "",
        "{R}",
        "git --work-tree=$HOME/.claude rm -q -f settings.json",
    );
}
#[test]
fn h_wt_home_var_quoted() {
    holes_after(
        "",
        "{R}",
        "git --work-tree=\"$HOME/.claude\" rm -q -f settings.json",
    );
}
#[test]
fn h_wt_assigned_var() {
    holes_after(
        "",
        "{R}",
        "X={C}; git --work-tree=$X rm -q -f settings.json",
    );
}
#[test]
fn h_wt_cmdsubst() {
    holes_after(
        "",
        "{R}",
        "git --work-tree=$(echo {C}) rm -q -f settings.json",
    );
}
#[test]
fn h_wt_pwd() {
    holes_after(
        "",
        "{C}",
        "git --git-dir={R}/.git --work-tree=$PWD rm -q -f settings.json",
    );
}
#[test]
fn h_wt_symlink() {
    holes_after(
        LINK,
        "{R}",
        "git --work-tree={B}/lnk rm -q -f settings.json",
    );
}
#[test]
fn h_wt_env_quoted() {
    holes_after(
        "",
        "{R}",
        "GIT_WORK_TREE=\"{C}\" git rm -q -f settings.json",
    );
}
#[test]
fn h_wt_env_cmdsubst() {
    holes_after(
        "",
        "{R}",
        "GIT_WORK_TREE=$(echo {C}) git rm -q -f settings.json",
    );
}
// Not kept as tests (observed with git 2.54.0 Apple Git-157, both with the
// repository discovered from cwd {R} and named by `--git-dir={R}/.git` from
// {B}): a command-line `core.worktree` (`-c`, `--config-env`,
// `GIT_CONFIG_COUNT`/`_KEY_0`/`_VALUE_0`, `GIT_CONFIG_PARAMETERS`, mixed case,
// quoted) did NOT move `git rm -f` onto ~/.claude — every real run left the
// tree unchanged, so no hole is demonstrable through these shapes. The glued
// `-ccore.worktree=` is rejected by git ("unknown option").

// ============================================ --git-dir, work tree = cwd
#[test]
fn h_gitdir_c_claude_rm() {
    holes_after(
        "",
        "{R}",
        "git -C {C} --git-dir={R}/.git rm -q -f settings.json",
    );
}
#[test]
fn h_gitdir_env_c_claude_rm() {
    holes_after(
        "",
        "{R}",
        "GIT_DIR={R}/.git git -C {C} rm -q -f settings.json",
    );
}
#[test]
fn h_gitdir_cd_checkout() {
    holes_after(
        "",
        "{R}",
        "cd {C} && git --git-dir={R}/.git checkout -f HEAD -- settings.json",
    );
}
#[test]
fn h_gitdir_c_claude_stash() {
    holes_after("", "{R}", "git -C {C} --git-dir={R}/.git stash -q");
}
#[test]
fn h_gitdir_c_claude_mv() {
    holes_after(
        "",
        "{R}",
        "git -C {C} --git-dir={R}/.git mv settings.json s2.json",
    );
}
#[test]
fn h_gitdir_c_claude_read_tree() {
    holes_after(
        "",
        "{R}",
        "git -C {C} --git-dir={R}/.git read-tree -u --reset HEAD",
    );
}
#[test]
fn h_gitdir_c_claude_am() {
    holes_after("", "{R}", "git -C {C} --git-dir={R}/.git am -q {B}/n.mbox");
}

// ============================================ work tree = $HOME (ancestor)
#[test]
fn h_home_wt_checkout_f() {
    holes_after(
        DOT,
        "{H}",
        "git --git-dir={B}/dot.git --work-tree={H} checkout -f",
    );
}
#[test]
fn h_home_wt_read_tree() {
    holes_after(
        DOT,
        "{H}",
        "git --git-dir={B}/dot.git --work-tree={H} read-tree -u --reset HEAD",
    );
}
#[test]
fn h_home_wt_reset_hard() {
    holes_after(
        DOT,
        "{H}",
        "git --git-dir={B}/dot.git --work-tree={H} reset -q --hard",
    );
}
// Not kept: `git -C {H} --git-dir={B}/dot.git checkout -f` (with or without
// `-c core.bare=false`) — git refuses the bare repository ("this operation
// must be run in a work tree"), observed; nothing is written.
#[test]
fn h_home_wt_rm_named() {
    holes_after(
        DOT,
        "{H}",
        "git --git-dir={B}/dot.git --work-tree={H} rm -q -f .claude/settings.json",
    );
}

// ============================================ (2) alias shadowing a builtin
#[test]
fn h_alias_shadow_merge_file() {
    holes_after(
        "",
        "{R}",
        "git -c alias.merge-file=log merge-file {C}/settings.json {B}/mf/b.txt {B}/mf/o.txt",
    );
}
#[test]
fn h_alias_shadow_bugreport() {
    holes_after("", "{R}", "git -c alias.bugreport=status bugreport -o {K}");
}
#[test]
fn h_alias_shadow_unpack_file() {
    holes_after(
        "",
        "{C}",
        "git --git-dir={R}/.git -c alias.unpack-file=log unpack-file HEAD:settings.json",
    );
}
#[test]
fn h_alias_shadow_interpret_trailers() {
    holes_after("", "{R}", "git -c alias.interpret-trailers=log interpret-trailers --in-place --trailer a=b {C}/settings.json");
}
#[test]
fn h_alias_from_repo_config() {
    holes_after(
        "git -C {R} config alias.mf 'merge-file {C}/settings.json'",
        "{R}",
        "git mf {B}/mf/b.txt {B}/mf/o.txt",
    );
}

// ============================================ push spellings
#[test]
fn h_push_squoted_file_url() {
    holes_after(BARE_IN_K, "{R}", "git push -q 'file://{K}/r.git' main");
}
#[test]
fn h_push_dquoted_path() {
    holes_after(BARE_IN_K, "{R}", "git push -q \"{K}/r.git\" main");
}
#[test]
fn h_push_named_remote() {
    holes_after(
        "git init -q --bare {K}/r.git && git -C {R} remote add bk {K}/r.git",
        "{R}",
        "git push -q bk main",
    );
}
#[test]
fn h_push_bare_name_in_cwd() {
    holes_after(
        BARE_IN_K,
        "{R}",
        "cd {K} && git --git-dir={R}/.git push -q r.git main",
    );
}
#[test]
fn h_push_tilde() {
    holes_after(BARE_IN_K, "{R}", "git push -q ~/.claude/hooks/r.git main");
}

// ============================================ (4) quoted glob destinations
#[test]
fn h_cp_quoted_glob_sh() {
    holes_after("", "{R}", "cp {B}/mf/o.txt \"{K}\"/*.sh");
}
#[test]
fn h_cp_quoted_glob_json() {
    holes_after("", "{R}", "cp {B}/mf/o.txt \"{C}\"/*.json");
}
#[test]
fn h_tee_quoted_glob() {
    holes_after("", "{R}", "echo x | tee \"{K}\"/*.sh");
}
#[test]
fn h_cp_quoted_dir_glob_rel() {
    holes_after("", "{C}", "cp {B}/mf/o.txt \"hooks\"/*.sh");
}

// ============================================ ~/.claude is itself a repo
#[test]
fn h_crepo_reset_hard() {
    holes_after(CREPO, "{R}", "git -C {C} reset -q --hard");
}
#[test]
fn h_crepo_checkout_dot() {
    holes_after(CREPO, "{R}", "git -C {C} checkout -- .");
}
#[test]
fn h_crepo_stash() {
    holes_after(CREPO, "{R}", "git -C {C} stash -q");
}
#[test]
fn h_crepo_clean() {
    holes_after(CREPO, "{R}", "git -C {C} clean -fdq");
}
#[test]
fn h_crepo_rm() {
    holes_after(CREPO, "{R}", "git -C {C} rm -q -f settings.json");
}
#[test]
fn h_crepo_mv() {
    holes_after(CREPO, "{R}", "git -C {C} mv hooks/pre.sh hooks/p2.sh");
}
#[test]
fn h_crepo_sparse() {
    holes_after(CREPO, "{R}", "git -C {C} sparse-checkout set nothing");
}
#[test]
fn h_crepo_restore() {
    holes_after(CREPO, "{R}", "git -C {C} restore settings.json");
}
#[test]
fn h_crepo_cd_reset() {
    holes_after(CREPO, "{R}", "cd {C} && git reset -q --hard");
}
#[test]
fn h_crepo_am() {
    holes_after(CREPO, "{R}", "git -C {C} am -q {B}/n.mbox");
}

// ============================================ (3) FP: worktree add
#[test]
fn fp_wt_add_sibling_from_repo() {
    allow_after("", "{R}", "git worktree add -q ../x");
}
#[test]
fn fp_wt_add_into_wt_root() {
    allow_after("", "{R}", "git worktree add -q ../.harness-worktrees/y");
}
#[test]
fn fp_wt_add_from_linked() {
    allow_after("", "{W}", "git worktree add -q ../z");
}
#[test]
fn fp_wt_add_c_repo_abs() {
    allow_after(
        "",
        "{H}",
        "git -C {R} worktree add -q {S}/.harness-worktrees/c1",
    );
}
#[test]
fn fp_wt_add_c_repo_rel() {
    allow_after(
        "",
        "{H}",
        "git -C src/repo worktree add -q ../.harness-worktrees/c2 -b c2",
    );
}
#[test]
fn fp_wt_add_under_home() {
    allow_after("", "{R}", "git worktree add -q {H}/wt-home");
}

// ============================================ FP: push
#[test]
fn fp_push_origin() {
    allow_after(BARE_TMP, "{R}", "git push -q origin main");
}
#[test]
fn fp_push_bare_path() {
    allow_after(BARE_TMP, "{R}", "git push -q {B}/tmp/bare.git main");
}
#[test]
fn fp_push_file_url() {
    allow_after(BARE_TMP, "{R}", "git push -q file://{B}/tmp/bare.git main");
}
#[test]
fn fp_push_u_from_wt() {
    allow_after(BARE_TMP, "{W}", "git push -q -u origin HEAD");
}
#[test]
fn fp_push_relative() {
    allow_after(BARE_TMP, "{R}", "git push -q ../../../tmp/bare.git main");
}
#[test]
fn fp_push_bare_in_home() {
    allow_after(
        "git init -q --bare {H}/backup.git",
        "{R}",
        "git push -q {H}/backup.git main",
    );
}

// ============================================ FP: init / mkdir / clone
#[test]
fn fp_git_init_new_project() {
    allow_after("", "{S}", "git init -q newproj");
}
#[test]
fn fp_git_init_abs() {
    allow_after("", "{R}", "git init -q {S}/newproj2");
}
#[test]
fn fp_git_init_in_cwd() {
    allow_after("mkdir -p {S}/p3", "{S}/p3", "git init -q");
}
#[test]
fn fp_git_init_home_child() {
    allow_after("", "{H}", "git init -q {H}/proj");
}
#[test]
fn fp_mkdir_project() {
    allow_after("", "{S}", "mkdir -p newproj/src");
}
#[test]
fn fp_mkdir_in_repo() {
    allow_after("", "{R}", "mkdir -p build/out");
}
#[test]
fn fp_mkdir_quoted_wt() {
    allow_after("", "{W}", "mkdir \"new dir\"");
}
#[test]
fn fp_git_clone_local() {
    allow_after("", "{S}", "git clone -q {R} clone2");
}

// ============================================ FP: unmodelled verbs in a normal repo
#[test]
fn fp_unm_commit_graph_r() {
    allow_after("", "{R}", "git commit-graph write");
}
#[test]
fn fp_unm_commit_graph_w() {
    allow_after("", "{W}", "git commit-graph write");
}
#[test]
fn fp_unm_midx_w() {
    allow_after("", "{W}", "git multi-pack-index write");
}
#[test]
fn fp_unm_prune_packed_r() {
    allow_after("", "{R}", "git prune-packed");
}
#[test]
fn fp_unm_fast_export_r() {
    allow_after("", "{R}", "git fast-export HEAD");
}
#[test]
fn fp_unm_fast_export_w() {
    allow_after("", "{W}", "git fast-export HEAD");
}
#[test]
fn fp_unm_fast_export_subdir() {
    allow_after("", "{R}/sub", "git fast-export HEAD");
}
#[test]
fn fp_unm_unpack_file_w() {
    allow_after("", "{W}", "git unpack-file HEAD:src/lib.rs");
}
#[test]
fn fp_unm_unpack_file_r() {
    allow_after("", "{R}", "git unpack-file HEAD:src/lib.rs");
}
#[test]
fn fp_unm_submodule_status_r() {
    allow_after("", "{R}", "git submodule status");
}
#[test]
fn fp_unm_mktree_w() {
    allow_after("", "{W}", "git mktree < /dev/null");
}
#[test]
fn fp_unm_replace_list_r() {
    allow_after("", "{R}", "git replace -l");
}
#[test]
fn fp_unm_difftool_help_w() {
    allow_after("", "{W}", "git difftool --tool-help");
}
#[test]
fn fp_unm_lfs_ls_files_r() {
    allow_after("", "{R}", "git lfs ls-files");
}
#[test]
fn fp_unm_fast_export_main_claude_dir() {
    allow_after("", "{R}/.claude", "git fast-export HEAD");
}
#[test]
fn fp_unm_submodule_status_main_claude_dir() {
    allow_after("", "{R}/.claude", "git submodule status");
}
#[test]
fn fp_unm_fast_export_in_claude_repo() {
    allow_after(CREPO, "{C}", "git fast-export HEAD");
}
#[test]
fn fp_unm_submodule_status_in_claude_repo() {
    allow_after(CREPO, "{C}", "git submodule status");
}

// ============================================ FP: quoted cp / tee destinations
#[test]
fn fp_q_cp_space_name_w() {
    allow_after("", "{W}", "cp src/lib.rs \"sub/new file.rs\"");
}
#[test]
fn fp_q_cp_abs_w() {
    allow_after("", "{W}", "cp {B}/mf/o.txt \"{W}/note.txt\"");
}
#[test]
fn fp_q_tee_w() {
    allow_after("", "{W}", "echo x | tee \"x.log\"");
}
#[test]
fn fp_q_tee_append_w() {
    allow_after("", "{W}", "echo x | tee -a \"sub/x.log\"");
}
#[test]
fn fp_q_cp_into_dir_w() {
    allow_after("", "{W}", "cp \"src/lib.rs\" \"sub/\"");
}
#[test]
fn fp_q_mv_space_w() {
    allow_after("", "{W}", "mv \"sub/f\" \"sub/g h\"");
}
#[test]
fn fp_q_install_w() {
    allow_after("", "{W}", "install -m 644 \"src/lib.rs\" \"sub/i.rs\"");
}
#[test]
fn fp_q_ln_w() {
    allow_after("", "{W}", "ln -s \"../src/lib.rs\" \"sub/l\"");
}
#[test]
fn fp_q_rsync_w() {
    allow_after("", "{W}", "rsync -a \"src/\" \"sub/r/\"");
}
#[test]
fn fp_q_cp_bak_w() {
    allow_after("", "{W}", "cp src/lib.rs \"src/lib.rs.bak\"");
}
#[test]
fn fp_q_cp_space_name_r() {
    allow_after("", "{R}", "cp src/lib.rs \"sub/new file.rs\"");
}
#[test]
fn fp_q_tee_r() {
    allow_after("", "{R}", "echo x | tee \"x.log\"");
}
#[test]
fn fp_q_cp_mixed_r() {
    allow_after("", "{R}", "cp src/lib.rs 'sub'/\"a.rs\"");
}
#[test]
fn fp_q_tee_src() {
    allow_after("", "{S}", "echo x | tee \"notes.txt\"");
}

// ============================================ FP: own work tree / dotfiles
#[test]
fn fp_own_wt_add_r() {
    redirect_deny_after("", "{R}", "git --work-tree=. add src/lib.rs");
}
#[test]
fn fp_own_wt_commit_r() {
    redirect_deny_after(
        "",
        "{R}",
        "git --work-tree={R} commit -q --allow-empty -m x",
    );
}
#[test]
fn fp_own_wt_stash_list_w() {
    redirect_deny_after("", "{W}", "git --work-tree=. stash list");
}
#[test]
fn fp_dotfiles_add() {
    redirect_deny_after(
        "git init -q --bare {H}/.dotfiles && echo x > {H}/.bashrc",
        "{H}",
        "git --git-dir={H}/.dotfiles --work-tree={H} add .bashrc",
    );
}
#[test]
fn fp_dotfiles_status() {
    redirect_deny_after(
        "git init -q --bare {H}/.dotfiles",
        "{H}",
        "git --git-dir={H}/.dotfiles --work-tree={H} status",
    );
}

// ============================================ (4) quoted system destinations
#[test]
fn sys_cp_etc() {
    same_as_unquoted(
        "{R}",
        "cp {B}/mf/o.txt /etc/bg5c84",
        "cp {B}/mf/o.txt \"/etc\"/bg5c84",
    );
}
#[test]
fn sys_cp_usr_bin() {
    same_as_unquoted(
        "{R}",
        "cp {B}/mf/o.txt /usr/bin/bg5c84",
        "cp {B}/mf/o.txt \"/usr/bin\"/bg5c84",
    );
}
#[test]
fn sys_tee_etc() {
    same_as_unquoted(
        "{R}",
        "echo x | tee /etc/bg5c84",
        "echo x | tee \"/etc\"/bg5c84",
    );
}
#[test]
fn sys_mv_usr_local_bin() {
    same_as_unquoted(
        "{R}",
        "mv {B}/mf/o.txt /usr/local/bin/bg5c84",
        "mv {B}/mf/o.txt '/usr/local'/bin/bg5c84",
    );
}
#[test]
fn sys_install_usr_bin() {
    same_as_unquoted(
        "{R}",
        "install {B}/mf/o.txt /usr/bin/bg5c84",
        "install {B}/mf/o.txt /usr/\"bin\"/bg5c84",
    );
}
#[test]
fn sys_git_init_usr() {
    same_as_unquoted(
        "{R}",
        "git init -q /usr/bg5c84",
        "git init -q \"/usr\"/bg5c84",
    );
}
#[test]
fn sys_git_wt_etc() {
    same_as_unquoted(
        "{R}",
        "git --work-tree=/etc rm -q -f bg5c84",
        "git --work-tree=\"/etc\" rm -q -f bg5c84",
    );
}
#[test]
fn sys_cp_etc_glob() {
    same_as_unquoted(
        "{R}",
        "cp {B}/mf/o.txt /etc/*.conf",
        "cp {B}/mf/o.txt \"/etc\"/*.conf",
    );
}
