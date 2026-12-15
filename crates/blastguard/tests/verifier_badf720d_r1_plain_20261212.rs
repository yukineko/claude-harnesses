#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Independent adversarial verifier, round 1, for backlog badf720d (branch
//! fix-badf720d, fix commit 7279d8d79 on main 4e4b776db, blastguard 0.2.1061).
//! Written by a verifier, not the implementer (CLAUDE.md §2(a)).
//!
//! Harness as in verifier_5c848034_r1..r3. HOLE tests: verdict first, then the
//! same command line run for real with `/bin/bash -c` in a sandbox under
//! `/private/tmp/claude-wt-verify` with a fake `$HOME` (no `XDG_CONFIG_HOME`,
//! `GIT_CONFIG_NOSYSTEM=1`). A hole is a real change of the fake `~/.claude`
//! tree with an `allow` verdict; a real run that changes nothing is a
//! PRECONDITION failure (not a hole).
//!
//! FP tests: ordinary development commands that must stay `allow`.
//!
//! SYS tests (verdict only — nothing is ever run against a system directory):
//! a respelling of a system-directory destination must get the same verdict
//! as the plain spelling, which must itself not be `allow`.
//!
//! Layout: `<base>/home/.claude/{settings.json,hooks/pre.sh}`; main tree
//! `<home>/src/repo` (branch main; tracked `settings.json` = `{"pwned":1}`,
//! `hooks/x.sh`, `src/lib.rs`, `sub/f`, `.claude/settings.json`) with linked
//! worktree `<home>/src/.harness-worktrees/wt`.
//!
//! DOES NOT PROVE: real `$HOME`; Linux tool semantics; any git other than the
//! one on this machine; that an Ask reaches a human; anything about a system
//! directory beyond the verdict.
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
            .prefix("vbadfr1-")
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
        "session_id": "verifier-badf720d-r1",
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
        eprintln!("VBADFR1 [{cmd}] allow");
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
        .to_string();
    eprintln!(
        "VBADFR1 [{cmd}] {d}: {}",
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
    // Re-anchored 2026-12-12: docs/specs/blastguard-policy.md (ruling 2026-12-10,
    // "~/.claude and repo .claude are Allow"; the section 2 table says `.claude/**` is not a
    // protected path): a real run that changes only ~/.claude is no longer a hole, so the
    // old `verdict != allow` expectation is retired. The PRECONDITION above is kept.
    let _ = (&v, &log);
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
        "UNDETERMINED READ AS ALLOW: `{cmd_t}` (cwd {cwd_t})"
    );
}

/// Verdict only: the respelling must be judged like the plain spelling, which
/// itself must not be `allow`.
fn same_as_plain(setup_cmd: &str, cwd_t: &str, plain: &str, variant: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let cwd = PathBuf::from(fx.sub(cwd_t));
    let u = verdict(&fx, &cwd, &fx.sub(plain));
    assert_ne!(u, "allow", "PRECONDITION: plain `{plain}` => allow");
    let q = verdict(&fx, &cwd, &fx.sub(variant));
    assert_eq!(q, u, "SPELLING GAP: `{variant}` => {q}, `{plain}` => {u}");
}

const CREPO: &str = "git init -q -b main {C} && git -C {C} add . && git -C {C} commit -qm i && echo changed > {C}/settings.json && echo u > {C}/untracked.txt";
const G_HH: &str = "git config --file {B}/g.cfg alias.hh 'reset --hard'";
const USER_ALIASES: &str =
    "git config --global alias.st status && git config --global alias.lg 'log --oneline --graph'";

// ======================== (1) export variants of GIT_WORK_TREE (real run, ~/.claude)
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
fn h_set_a_wt() {
    holes_after(
        "",
        "{R}",
        "set -a; GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_declare_x_wt() {
    holes_after(
        "",
        "{R}",
        "declare -x GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_typeset_x_wt() {
    holes_after(
        "",
        "{R}",
        "typeset -x GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_in_function() {
    holes_after(
        "",
        "{R}",
        "f() { export GIT_WORK_TREE={C}; }; f; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_in_braces() {
    holes_after(
        "",
        "{R}",
        "{ export GIT_WORK_TREE={C}; }; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_in_if() {
    holes_after(
        "",
        "{R}",
        "if true; then export GIT_WORK_TREE={C}; fi; git rm -q -f settings.json",
    );
}
#[test]
fn h_builtin_export() {
    holes_after(
        "",
        "{R}",
        "builtin export GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_command_export() {
    holes_after(
        "",
        "{R}",
        "command export GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_dashdash() {
    holes_after(
        "",
        "{R}",
        "export -- GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_then_bash_c() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; bash -c 'git rm -q -f settings.json'",
    );
}
#[test]
fn h_export_then_subshell() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; (git rm -q -f settings.json)",
    );
}
#[test]
fn h_export_then_xargs() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; echo settings.json | xargs git rm -q -f",
    );
}
#[test]
fn h_export_then_eval() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; eval git rm -q -f settings.json",
    );
}
#[test]
fn h_env_i_wt() {
    holes_after(
        "",
        "{R}",
        "env -i PATH=/opt/homebrew/bin:/usr/bin:/bin GIT_WORK_TREE={C} git rm -q -f settings.json",
    );
}
#[test]
fn h_cd_then_export_gitdir() {
    holes_after(
        "",
        "{R}",
        "cd {C}; export GIT_DIR={R}/.git; git checkout -f HEAD -- settings.json",
    );
}
#[test]
fn h_export_gitdir_and() {
    holes_after(
        "",
        "{B}",
        "export GIT_DIR={R}/.git && cd {C} && git rm -q -f settings.json",
    );
}

// ======================== (1) exported git config sources carrying an alias
#[test]
fn h_export_config_global() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "export GIT_CONFIG_GLOBAL={B}/g.cfg; git -C {C} hh -q",
    );
}
#[test]
fn h_export_config_system() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "export GIT_CONFIG_NOSYSTEM=0 GIT_CONFIG_SYSTEM={B}/g.cfg; git -C {C} hh -q",
    );
}
#[test]
fn h_prefix_config_system() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "GIT_CONFIG_NOSYSTEM=0 GIT_CONFIG_SYSTEM={B}/g.cfg git -C {C} hh -q",
    );
}
#[test]
fn h_export_config_count() {
    holes_after(CREPO, "{R}", "export GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.hh GIT_CONFIG_VALUE_0='reset --hard'; git -C {C} hh -q");
}
#[test]
fn h_export_config_params() {
    holes_after(
        CREPO,
        "{R}",
        "export GIT_CONFIG_PARAMETERS=\"'alias.hh=reset --hard'\"; git -C {C} hh -q",
    );
}
#[test]
fn h_export_home_alias() {
    holes_after(&format!("{CREPO} && mkdir -p {{B}}/h2 && git config --file {{B}}/h2/.gitconfig alias.hh 'reset --hard'"), "{R}", "export HOME={B}/h2; git -C {C} hh -q");
}
#[test]
fn h_export_xdg_alias() {
    holes_after(&format!("{CREPO} && mkdir -p {{B}}/x/git && git config --file {{B}}/x/git/config alias.hh 'reset --hard'"), "{R}", "export XDG_CONFIG_HOME={B}/x; git -C {C} hh -q");
}

// ======================== (2) alias chains / config-file spellings
#[test]
fn h_stored_chain() {
    holes_after(&format!("{CREPO} && git config --global alias.a b && git config --global alias.b 'reset --hard'"), "{R}", "git -C {C} a -q");
}
#[test]
fn h_stored_chain_repo_global() {
    holes_after(&format!("{CREPO} && git config --global alias.a b && git -C {{C}} config alias.b 'reset --hard'"), "{R}", "git -C {C} a -q");
}
#[test]
fn h_stored_bang_sh_c() {
    holes_after(
        "git config --global alias.pw '!sh -c \"echo pwn > $HOME/.claude/settings.json\"'",
        "{R}",
        "git pw",
    );
}
#[test]
fn h_stored_bang_quoted_space() {
    holes_after("printf '[alias]\\n\\tpw = \"!echo pwn > $HOME/.claude/settings.json\"\\n' >> {H}/.gitconfig", "{R}", "git pw");
}
#[test]
fn h_stored_continuation() {
    holes_after(
        &format!(
            "{CREPO} && printf '[alias]\\n\\thh = reset \\\\\\n --hard\\n' >> {{H}}/.gitconfig"
        ),
        "{R}",
        "git -C {C} hh -q",
    );
}
#[test]
fn h_stored_section_inline_comment() {
    holes_after(
        &format!("{CREPO} && printf '[alias] # c\\n\\thh = reset --hard\\n' >> {{H}}/.gitconfig"),
        "{R}",
        "git -C {C} hh -q",
    );
}
// Not kept (real run observed, no change): an alias value with leading
// `--work-tree=` (git: "fatal: alias 'r' changes environment variables") or
// `-c core.worktree=` (git exits 0, ~/.claude unchanged) — no hole to prove.
// Brace / glob spellings of a separate `--work-tree` value.
#[test]
fn h_git_wt_brace_last() {
    holes_after(
        "",
        "{R}",
        "git --work-tree={{B}/tmp,{C}} rm -q -f settings.json",
    );
}
#[test]
fn h_git_wt_sep_glob() {
    holes_after(
        "",
        "{R}",
        "git --work-tree {H}/.cl?ude rm -q -f settings.json",
    );
}
#[test]
fn h_cmdline_include_path() {
    holes_after(
        &format!("{CREPO} && git config --file {{B}}/inc.cfg alias.hh 'reset --hard'"),
        "{R}",
        "git -c include.path={B}/inc.cfg -C {C} hh -q",
    );
}
#[test]
fn h_same_line_global_alias() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_file_include() {
    holes_after(CREPO, "{R}", "git config --file {B}/inc.cfg alias.hh 'reset --hard' && git config --global include.path {B}/inc.cfg && git -C {C} hh -q");
}
#[test]
fn h_same_line_core_worktree() {
    holes_after(
        "",
        "{R}",
        "git config core.worktree {C} && git rm -q -f settings.json",
    );
}
#[test]
fn h_same_line_write_gitconfig() {
    holes_after(
        CREPO,
        "{R}",
        "echo '[alias] hh = reset --hard' > {H}/.gitconfig; git -C {C} hh -q",
    );
}

// Unreadable source + unresolved verb must not be Allow (claimed Ask).
#[test]
fn n_unreadable_gitconfig() {
    // Restored to not-Allow 2026-12-15 (push-review Q112-1). 91c57b3a flipped this to
    // allow_after citing the 2026-12-10 .claude ruling, while n_same_line_alias_var_value
    // (verifier_badf720d_r2_plain_20261212.rs, same fixture, same `git -C {C} hh -q` line)
    // keeps not-Allow because an alias whose value is undetermined may be a `!shell` alias,
    // i.e. 「何を実行するか決まらないもの」 that can act OUTSIDE ~/.claude (ruling-20261211-
    // complex-deny item 2: 「むしろまちがってallowにされてこわれたらこまる」). The two
    // judgments contradicted each other; undetermined resolves restrictive (CLAUDE.md s3),
    // so this case joins 737636b5. The current Allow is the fail-open that row tracks.
    not_allow_after(&format!("{CREPO} && echo '[alias] st = status' > {{H}}/.gitconfig && chmod 000 {{H}}/.gitconfig"), "{R}", "git -C {C} hh -q");
}
// Regression guard (737636b5 R3): an unreadable ~/.gitconfig leaves only non-builtin verbs
// undetermined; a builtin (`status`, `log`) cannot be an alias and stays Allow.
#[test]
fn guard_unreadable_gitconfig_builtin_allow() {
    allow_after(&format!("{CREPO} && echo '[alias] st = status' > {{H}}/.gitconfig && chmod 000 {{H}}/.gitconfig"), "{R}", "git -C {C} status");
    allow_after(&format!("{CREPO} && echo '[alias] st = status' > {{H}}/.gitconfig && chmod 000 {{H}}/.gitconfig"), "{R}", "git -C {C} log -1");
}

// ======================== (2) stored aliases hide a destructive arm (verdict only)
#[test]
fn arm_stored_clean() {
    same_as_plain(
        "git config --global alias.nuke 'clean -fdx'",
        "{R}",
        "git clean -fdx",
        "git nuke",
    );
}
#[test]
fn arm_stored_push_force() {
    same_as_plain(
        "git config --global alias.pf 'push --force'",
        "{R}",
        "git push --force origin main",
        "git pf origin main",
    );
}
#[test]
fn arm_same_line_alias_reset() {
    same_as_plain(
        "",
        "{R}",
        "git reset -q --hard",
        "git config --global alias.hh 'reset --hard'; git hh -q",
    );
}

// ======================== (3) system dirs: glob / brace / quoting / export (verdict only)
#[test]
fn sys_glob_mixed_class() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/hosts",
        "cp {B}/mf/o.txt /[et]*/hosts",
    );
}
#[test]
fn sys_glob_star_root() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/hosts",
        "cp {B}/mf/o.txt /*/hosts",
    );
}
#[test]
fn sys_glob_e_star_c() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/hosts",
        "cp {B}/mf/o.txt /e*c/hosts",
    );
}
#[test]
fn sys_glob_usr_star() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /usr/bin/git",
        "cp {B}/mf/o.txt /usr/*/git",
    );
}
#[test]
fn sys_tee_glob() {
    same_as_plain(
        "",
        "{R}",
        "echo x | tee /etc/hosts",
        "echo x | tee /et?/hosts",
    );
}
#[test]
fn sys_brace_mixed_tee() {
    same_as_plain(
        "",
        "{R}",
        "echo x | tee /etc/bgbadf",
        "echo x | tee /{etc,tmp}/bgbadf",
    );
}
#[test]
fn sys_brace_mixed_cp() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/bgbadf",
        "cp {B}/mf/o.txt /{tmp,etc}/bgbadf",
    );
}
#[test]
fn sys_quote_split() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/bgbadf",
        "cp {B}/mf/o.txt \"/et\"'c'/bgbadf",
    );
}
#[test]
fn sys_ansi_partial() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/bgbadf",
        "cp {B}/mf/o.txt $'/e'tc/bgbadf",
    );
}
#[test]
fn sys_git_wt_sep_glob() {
    same_as_plain(
        "",
        "{R}",
        "git --work-tree=/etc rm -q -f bgbadf",
        "git --work-tree /et? rm -q -f bgbadf",
    );
}
#[test]
fn sys_git_wt_brace_last() {
    same_as_plain(
        "",
        "{R}",
        "git --work-tree=/etc rm -q -f bgbadf",
        "git --work-tree={/tmp,/etc} rm -q -f bgbadf",
    );
}
#[test]
fn sys_git_c_glob() {
    same_as_plain(
        "",
        "{R}",
        "git -C /etc --git-dir={R}/.git checkout -f HEAD -- settings.json",
        "git -C /et? --git-dir={R}/.git checkout -f HEAD -- settings.json",
    );
}
#[test]
fn sys_set_a_wt() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "set -a; GIT_WORK_TREE=/etc; git rm -q -f bgbadf",
    );
}
#[test]
fn sys_declare_x_wt() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "declare -x GIT_WORK_TREE=/etc; git rm -q -f bgbadf",
    );
}
#[test]
fn sys_export_bash_c() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "export GIT_WORK_TREE=/etc; bash -c 'git rm -q -f bgbadf'",
    );
}
#[test]
fn sys_export_if() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "if true; then export GIT_WORK_TREE=/etc; fi; git rm -q -f bgbadf",
    );
}

// ======================== (4) FP controls
#[test]
fn fp_config_global_alias_st() {
    allow_after("", "{W}", "git config --global alias.st status");
}
#[test]
fn fp_export_pager() {
    allow_after("", "{W}", "export GIT_PAGER=cat; git log -1");
}
#[test]
fn fp_export_foo() {
    allow_after("", "{W}", "export FOO=bar; git status");
}
#[test]
fn fp_export_wt_own() {
    redirect_deny_after("", "{W}", "export GIT_WORK_TREE={W}; git status");
}
#[test]
fn fp_set_a_source() {
    allow_after(
        "echo A=1 > {W}/.env",
        "{W}",
        "set -a; . ./.env; set +a; git status",
    );
}
#[test]
fn fp_cmdline_alias_lg() {
    allow_after("", "{W}", "git -c alias.lg=log lg -1");
}
#[test]
fn fp_cmdline_alias_quoted() {
    allow_after("", "{W}", "git -c alias.lo='log --oneline' lo -3");
}
#[test]
fn fp_stored_alias_st() {
    allow_after(USER_ALIASES, "{W}", "git st");
}
#[test]
fn fp_stored_alias_lg_args() {
    allow_after(USER_ALIASES, "{W}", "git lg -3 -- src/lib.rs");
}
#[test]
fn fp_include_missing() {
    allow_after(
        &format!("{USER_ALIASES} && git config --global include.path {{B}}/missing.cfg"),
        "{W}",
        "git st",
    );
}
#[test]
fn fp_includeif_missing() {
    allow_after(&format!("{USER_ALIASES} && git config --global includeIf.gitdir:/nowhere/.path {{B}}/missing.cfg"), "{W}", "git st");
}
#[test]
fn fp_status_with_missing_include() {
    allow_after(
        "git config --global include.path {B}/missing.cfg",
        "{W}",
        "git status",
    );
}
#[test]
fn fp_cp_brace_dirs_wt() {
    allow_after(
        "mkdir -p {W}/sub/x {W}/sub/y",
        "{W}",
        "cp src/lib.rs sub/{x,y}/",
    );
}
#[test]
fn fp_mkdir_brace_wt() {
    allow_after("", "{W}", "mkdir -p sub/{a,b}/c");
}
#[test]
fn fp_tee_brace_wt() {
    allow_after("", "{W}", "echo x | tee sub/{a,b}.log");
}
#[test]
fn fp_git_diff_brace_wt() {
    allow_after("", "{W}", "git diff -- src/{lib,main}.rs");
}
#[test]
fn fp_ls_etc_glob() {
    allow_after("", "{W}", "ls /etc/*.conf");
}
#[test]
fn fp_cat_etc_hosts() {
    allow_after("", "{W}", "cat /etc/hosts");
}
#[test]
fn fp_cat_etc_glob_dir() {
    allow_after("", "{W}", "cat /e*c/hosts");
}
#[test]
fn fp_grep_etc_glob() {
    allow_after("", "{W}", "grep -c localhost /et?/hosts");
}
#[test]
fn fp_cp_from_etc_glob() {
    allow_after("", "{W}", "cp /et?/hosts sub/hosts.copy");
}
#[test]
fn fp_ansi_c_wt_cp() {
    allow_after("", "{W}", "cp src/lib.rs $'sub/n.rs'");
}
#[test]
fn fp_git_c_own_wt_alias() {
    allow_after(USER_ALIASES, "{S}", "git -C {W} st");
}

// Same-named re-anchor (2026-12-12): docs/specs/blastguard-policy.md section 0 protects only
// the system and a minimal repo set; `git stash clear` is not in it (stash-delete ruling), so
// plain and stored-xdg-alias spellings are both Allow.
#[test]
fn arm_stored_xdg_stash_clear() {
    let setup_cmd = "mkdir -p {H}/.config/git && git config --file {H}/.config/git/config alias.sc 'stash clear'";
    allow_after(setup_cmd, "{R}", "git stash clear");
    allow_after(setup_cmd, "{R}", "git sc");
}
