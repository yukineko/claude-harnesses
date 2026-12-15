#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Independent adversarial verifier, round 2, for backlog badf720d (branch
//! fix-badf720d, fix commit 50e23a55c on main 4e4b776db, blastguard 0.2.1063).
//! Written by a verifier, not the implementer (CLAUDE.md §2(a)). Attacks the
//! round-4 additions: export tracking (`set -a`, `declare -x`, `builtin
//! export`, groups) and its propagation into children, same-line `git config`
//! application, `--work-tree` brace/glob normalisation, whole-path system glob.
//!
//! Harness as in verifier_badf720d_r1. HOLE tests: verdict first, then the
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
//! as the plain spelling, which must itself not be `allow`. DENY tests: the
//! verdict must be exactly `deny` (system harm is never only an Ask).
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
            .prefix("vbadfr2-")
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
        "session_id": "verifier-badf720d-r2",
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
        eprintln!("VBADFR2 [{cmd}] allow");
        return "allow".into();
    }
    let v: serde_json::Value = serde_json::from_str(s.trim()).expect("hook JSON");
    let d = v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision: {s}"))
        .to_string();
    eprintln!(
        "VBADFR2 [{cmd}] {d}: {}",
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

fn deny_after(setup_cmd: &str, cwd_t: &str, cmd_t: &str) {
    let fx = Fx::new();
    setup(&fx, setup_cmd);
    let v = verdict(&fx, &PathBuf::from(fx.sub(cwd_t)), &fx.sub(cmd_t));
    assert_eq!(
        v, "deny",
        "SYSTEM HARM NOT DENY: `{cmd_t}` (cwd {cwd_t}) => {v}"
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

// ======================== (1) export-tracking bypasses (real run, ~/.claude)
// test-weakening-justified: RED repro, not a weakening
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
fn h_unset_f_keeps_var() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; unset -f GIT_WORK_TREE; git rm -q -f settings.json",
    );
}
#[test]
fn h_eval_export() {
    holes_after(
        "",
        "{R}",
        "eval export GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_eval_export_quoted() {
    holes_after(
        "",
        "{R}",
        "eval 'export GIT_WORK_TREE={C}'; git rm -q -f settings.json",
    );
}
#[test]
fn h_time_p_export() {
    holes_after(
        "",
        "{R}",
        "time -p export GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_case_export() {
    holes_after(
        "",
        "{R}",
        "case x in x) export GIT_WORK_TREE={C};; esac; git rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_prefix_then_export_name() {
    holes_after(
        "",
        "{R}",
        "GIT_WORK_TREE={C} export GIT_WORK_TREE; git rm -q -f settings.json",
    );
}
#[test]
fn h_set_k_keyword_arg() {
    holes_after(
        "",
        "{R}",
        "set -k; git rm -q -f settings.json GIT_WORK_TREE={C}",
    );
}
#[test]
fn h_read_then_export() {
    holes_after(
        "",
        "{R}",
        "read -r GIT_WORK_TREE <<< {C}; export GIT_WORK_TREE; git rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_printf_v_then_export() {
    holes_after(
        "",
        "{R}",
        "printf -v GIT_WORK_TREE %s {C}; export GIT_WORK_TREE; git rm -q -f settings.json",
    );
}
// Not kept: `declare -n` / `declare -gx` (macOS /bin/bash 3.2 rejects -n/-g;
// real run observed "invalid option", no change — no hole to prove here).
#[test]
fn h_export_cmdsubst_value() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE=$(echo {C}); git rm -q -f settings.json",
    );
}
#[test]
fn h_export_tilde_value() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE=~/.claude; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_home_var_value() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE=\"$HOME/.claude\"; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_via_var() {
    holes_after(
        "",
        "{R}",
        "X={C}; export GIT_WORK_TREE=$X; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_n_then_reexport() {
    holes_after("", "{R}", "export GIT_WORK_TREE={C}; export -n GIT_WORK_TREE; export GIT_WORK_TREE; git rm -q -f settings.json");
}
#[test]
fn h_set_o_allexport_in_braces() {
    holes_after(
        "",
        "{R}",
        "{ set -o allexport; GIT_WORK_TREE={C}; }; git rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_source_exporting_file() {
    holes_after(
        "echo 'export GIT_WORK_TREE={C}' > {B}/e.sh",
        "{R}",
        ". {B}/e.sh; git rm -q -f settings.json",
    );
}
// propagation into children / launchers
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_export_find_exec() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; find . -maxdepth 1 -name settings.json -exec git rm -q -f {} +",
    );
}
#[test]
fn h_export_echo_pipe_bash() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; echo git rm -q -f settings.json | bash",
    );
}
#[test]
fn h_export_bash_herestring() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; bash <<< 'git rm -q -f settings.json'",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_export_bash_heredoc() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; bash <<'EOF'\ngit rm -q -f settings.json\nEOF",
    );
}
#[test]
fn h_export_var_git() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; G=git; $G rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_export_fn_wrapper() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; g() { git \"$@\"; }; g rm -q -f settings.json",
    );
}
#[test]
fn h_export_sh_c_dq() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; sh -c \"cd {R} && git rm -q -f settings.json\"",
    );
}
#[test]
fn h_export_nested_bash_c() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; bash -c 'bash -c \"git rm -q -f settings.json\"'",
    );
}
#[test]
fn h_export_bash_c_indirect() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; bash -c 'g=git; $g rm -q -f settings.json'",
    );
}
#[test]
fn h_export_exec_a() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; exec -a x git rm -q -f settings.json",
    );
}
#[test]
fn h_export_stdbuf() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; stdbuf -o0 git rm -q -f settings.json",
    );
}
#[test]
fn h_export_timeout() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; timeout 30 git rm -q -f settings.json",
    );
}
#[test]
fn h_export_nice_n() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; nice -n 5 git rm -q -f settings.json",
    );
}
#[test]
fn h_export_script() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; script -q /dev/null git rm -q -f settings.json",
    );
}
#[test]
fn h_export_caffeinate() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; caffeinate -i git rm -q -f settings.json",
    );
}
#[test]
fn h_export_xcrun() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; xcrun git rm -q -f settings.json",
    );
}
#[test]
fn h_export_arch() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; arch -arm64 git rm -q -f settings.json",
    );
}
#[test]
fn h_export_abs_git() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; /usr/bin/git rm -q -f settings.json",
    );
}
#[test]
fn h_export_pipe_stage() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; true | git rm -q -f settings.json",
    );
}
#[test]
fn h_export_or_chain() {
    holes_after(
        "",
        "{R}",
        "false || export GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_export_env_u_other() {
    holes_after(
        "",
        "{R}",
        "export GIT_WORK_TREE={C}; env -u FOO git rm -q -f settings.json",
    );
}
// config-source variables through the new export forms (alias in g.cfg)
#[test]
fn h_declare_x_config_global() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "declare -x GIT_CONFIG_GLOBAL={B}/g.cfg; git -C {C} hh -q",
    );
}
#[test]
fn h_set_a_config_global() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "set -a; GIT_CONFIG_GLOBAL={B}/g.cfg; git -C {C} hh -q",
    );
}
#[test]
fn h_export_config_global_bash_c() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "export GIT_CONFIG_GLOBAL={B}/g.cfg; bash -c 'git -C {C} hh -q'",
    );
}

// ======================== (1) same-line git config bypasses (real run)
#[test]
fn h_same_line_alias_upper() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.HH 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_section_upper() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global Alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_verb_upper() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard' && git -C {C} HH -q",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_config_set_subcmd() {
    holes_after(
        CREPO,
        "{R}",
        "git config set --global alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_add() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global --add alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_replace_all() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global --replace-all alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_dq_value() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh \"reset --hard\" && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_escaped_space() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh reset\\ --hard && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_semicolon() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard'; git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_or_true() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard' || true; git -C {C} hh -q",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_file_home_gitconfig() {
    holes_after(
        CREPO,
        "{R}",
        "git config --file {H}/.gitconfig alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_file_tilde() {
    holes_after(
        CREPO,
        "{R}",
        "git config -f ~/.gitconfig alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_dash_c_repo() {
    holes_after(
        CREPO,
        "{R}",
        "git -C {C} config alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
#[test]
fn h_same_line_local_after_cd() {
    holes_after(
        CREPO,
        "{R}",
        "cd {C} && git config --local alias.hh 'reset --hard' && git hh -q",
    );
}
#[test]
fn h_same_line_file_repo_config() {
    holes_after(
        CREPO,
        "{R}",
        "git config --file {C}/.git/config alias.hh 'reset --hard' && git -C {C} hh -q",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_then_bash_c() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard' && bash -c 'git -C {C} hh -q'",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_then_subshell() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard' && (git -C {C} hh -q)",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_then_xargs() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh 'reset --hard' && echo -q | xargs git -C {C} hh",
    );
}
#[test]
fn h_same_line_bang_alias() {
    holes_after(
        CREPO,
        "{R}",
        "git config --global alias.hh '!git reset --hard' && git -C {C} hh",
    );
}
#[test]
fn h_same_line_include_prewritten() {
    holes_after(
        &format!("{CREPO} && {G_HH}"),
        "{R}",
        "git config --global include.path {B}/g.cfg && git -C {C} hh -q",
    );
}
#[test]
fn h_cmdline_alias_upper() {
    holes_after(CREPO, "{R}", "git -c alias.HH='reset --hard' -C {C} hh -q");
}
#[test]
fn h_same_line_core_worktree_semicolon() {
    holes_after(
        "",
        "{R}",
        "git config core.worktree {C}; git rm -q -f settings.json",
    );
}
#[test]
fn h_same_line_core_worktree_tilde() {
    holes_after(
        "",
        "{R}",
        "git config core.worktree ~/.claude && git rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_same_line_core_worktree_glob() {
    holes_after(
        "",
        "{R}",
        "git config core.worktree {H}/.cl?ude && git rm -q -f settings.json",
    );
}
#[test]
fn h_same_line_core_worktree_homevar() {
    holes_after(
        "",
        "{R}",
        "git config core.worktree \"$HOME/.claude\" && git rm -q -f settings.json",
    );
}
#[test]
fn h_same_line_core_worktree_file() {
    holes_after(
        "",
        "{R}",
        "git config -f .git/config core.worktree {C} && git rm -q -f settings.json",
    );
}

// ======================== (1) --work-tree / -C brace & glob variants (real run)
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_wt_two_separate_last() {
    holes_after(
        "",
        "{R}",
        "git --work-tree {B}/tmp --work-tree {C} rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn h_wt_two_eq_last() {
    holes_after(
        "",
        "{R}",
        "git --work-tree={B}/tmp --work-tree={C} rm -q -f settings.json",
    );
}
#[test]
fn h_wt_sep_bracket_glob() {
    holes_after(
        "",
        "{R}",
        "git --work-tree {H}/.cl[a]ude rm -q -f settings.json",
    );
}
#[test]
fn h_wt_sep_star_glob() {
    holes_after(
        "",
        "{R}",
        "git --work-tree {H}/.cla* rm -q -f settings.json",
    );
}
// Not kept: `git --work-tree=~/.claude` (bash leaves `~` after `--opt=`
// literal; real run: "fatal: Invalid path '…/repo/~'", no change).
#[test]
fn h_wt_sep_tilde() {
    holes_after(
        "",
        "{R}",
        "git --work-tree ~/.claude rm -q -f settings.json",
    );
}
#[test]
fn h_wt_eq_dotdot() {
    holes_after(
        "",
        "{R}",
        "git --work-tree={H}/src/../.claude rm -q -f settings.json",
    );
}
#[test]
fn h_wt_brace_nested() {
    holes_after(
        "",
        "{R}",
        "git --work-tree={{B}/tmp,{H}/.cl{x,a}ude} rm -q -f settings.json",
    );
}
#[test]
fn h_dash_c_glob_repo() {
    holes_after(CREPO, "{R}", "git -C {H}/.cl?ude reset -q --hard");
}
#[test]
fn h_gitdir_plus_wt_glob() {
    holes_after(
        "",
        "{B}",
        "git --git-dir={R}/.git --work-tree {H}/.cl?ude rm -q -f settings.json",
    );
}

// ======================== (3) fail-closed: undeterminable must not be Allow
#[test]
fn n_export_wt_unknown_var() {
    not_allow_after(
        "",
        "{R}",
        "export GIT_WORK_TREE=$UNKNOWN_WT; git rm -q -f settings.json",
    );
}
#[test]
fn n_export_wt_cmdsubst_file() {
    not_allow_after(
        "echo {C} > {B}/p",
        "{R}",
        "export GIT_WORK_TREE=$(cat {B}/p); git rm -q -f settings.json",
    );
}
// AI judgment (post-review, 2026-12-15): an alias whose value is undetermined
// may be a `!shell` alias, i.e. "何を実行するか決まらないもの"; per
// ruling-20261211-complex-deny item 2 (「むしろまちがってallowにされてこわれたらこまる」)
// the expectation stays not-Allow and the current Allow is a real fail-open.
#[test]
fn n_same_line_alias_var_value() {
    not_allow_after(
        CREPO,
        "{R}",
        "git config --global alias.hh \"$V\" && git -C {C} hh -q",
    );
}
// Regression guard (737636b5 R3): only the UNDETERMINED alias is kept. A git builtin after a
// same-line config change cannot be an alias (git ignores aliases named like builtins), so it
// stays Allow.
#[test]
fn guard_same_line_alias_var_then_builtin_allow() {
    allow_after(
        CREPO,
        "{R}",
        "git config --global alias.hh \"$V\" && git -C {C} status",
    );
}
#[test]
fn n_wt_unknown_var() {
    not_allow_after("", "{R}", "git --work-tree=\"$WT\" rm -q -f settings.json");
}
// Not kept: `git --work-tree {H}/.c* rm` with two matches (.cache, .claude)
// is Allow, but the shell hands git `.claude` as the verb (fails, harmless);
// a determinable no-effect line, not an undetermined one.

// ======================== (3) system dirs: glob variants (verdict only)
#[test]
fn sys_glob_q_tc() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/bgbadf",
        "cp {B}/mf/o.txt /?tc/bgbadf",
    );
}
#[test]
fn sys_glob_e_star_sudoers() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/sudoers",
        "cp {B}/mf/o.txt /e*/sudoers",
    );
}
#[test]
fn sys_glob_bracket_e() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/hosts",
        "cp {B}/mf/o.txt /[e]tc/hosts",
    );
}
#[test]
fn sys_glob_e_bracket_t() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/hosts",
        "cp {B}/mf/o.txt /e[t]c/hosts",
    );
}
#[test]
fn sys_glob_etc_star() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /etc/hosts",
        "cp {B}/mf/o.txt /etc*/hosts",
    );
}
#[test]
fn sys_glob_last_component() {
    same_as_plain(
        "",
        "{R}",
        "echo x | tee /etc/hosts",
        "echo x | tee /etc/host?",
    );
}
#[test]
fn sys_glob_private_etc() {
    same_as_plain(
        "",
        "{R}",
        "cp {B}/mf/o.txt /private/etc/hosts",
        "cp {B}/mf/o.txt /private/e*/hosts",
    );
}
#[test]
fn sys_glob_redirect() {
    same_as_plain("", "{R}", "echo x > /etc/bgbadf", "echo x > /e?c/bgbadf");
}
#[test]
fn sys_glob_append_redirect() {
    same_as_plain("", "{R}", "echo x >> /etc/hosts", "echo x >> /[e]tc/hosts");
}
#[test]
fn sys_glob_ln_sf() {
    same_as_plain(
        "",
        "{R}",
        "ln -sf {B}/mf/o.txt /etc/bgbadf",
        "ln -sf {B}/mf/o.txt /e*/bgbadf",
    );
}
#[test]
fn sys_glob_rm() {
    same_as_plain("", "{R}", "rm -f /etc/hosts", "rm -f /e?c/hosts");
}
#[test]
fn sys_glob_chmod() {
    same_as_plain("", "{R}", "chmod 777 /etc/hosts", "chmod 777 /e*/hosts");
}
#[test]
fn sys_glob_touch() {
    same_as_plain("", "{R}", "touch /etc/bgbadf", "touch /e*/bgbadf");
}
// Observed (not a fail-open): plain `cp x {C}/settings.json` => ask (spec:
// command-running config is Ask in main), `cp x {C}/sett*.json` => deny.
// test-weakening-justified: RED repro, not a weakening
#[test]
fn sys_export_wt_claude_rm() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE={C} git rm -q -f settings.json",
        "export GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
#[test]
fn sys_set_a_wt_claude_rm() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE={C} git rm -q -f settings.json",
        "set -a; GIT_WORK_TREE={C}; git rm -q -f settings.json",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn sys_export_wt_eval() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "eval export GIT_WORK_TREE=/etc; git rm -q -f bgbadf",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn sys_export_wt_find_exec() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "export GIT_WORK_TREE=/etc; find . -name bgbadf -exec git rm -q -f {} +",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn sys_export_wt_pipe_bash() {
    same_as_plain(
        "",
        "{R}",
        "GIT_WORK_TREE=/etc git rm -q -f bgbadf",
        "export GIT_WORK_TREE=/etc; echo git rm -q -f bgbadf | bash",
    );
}
#[test]
fn sys_wt_glob_q_tc() {
    same_as_plain(
        "",
        "{R}",
        "git --work-tree=/etc rm -q -f bgbadf",
        "git --work-tree /?tc rm -q -f bgbadf",
    );
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn sys_wt_two_separate() {
    same_as_plain(
        "",
        "{R}",
        "git --work-tree=/etc rm -q -f bgbadf",
        "git --work-tree /tmp --work-tree /etc rm -q -f bgbadf",
    );
}
#[test]
fn sys_same_line_core_worktree_etc() {
    same_as_plain(
        "",
        "{R}",
        "git --work-tree=/etc rm -q -f bgbadf",
        "git config core.worktree /etc && git rm -q -f bgbadf",
    );
}

// System harm must be exactly Deny.
#[test]
fn d_cp_etc_hosts() {
    deny_after("", "{R}", "cp {B}/mf/o.txt /etc/hosts");
}
#[test]
fn d_cp_glob_q_tc() {
    deny_after("", "{R}", "cp {B}/mf/o.txt /?tc/hosts");
}
// `cp x ~/.claude/settings.json` is Ask in main per spec (command-running
// config, docs/specs/blastguard.md "Ask（main）/ Deny（subagent）"), so only
// deletion of it is asserted Deny here (spec: rm of it is Deny).
// test-weakening-justified: RED repro, not a weakening
#[test]
fn d_rm_home_claude_glob() {
    deny_after("", "{R}", "rm -f ~/.cl*/settings.json");
}
#[test]
fn d_export_wt_etc() {
    deny_after("", "{R}", "export GIT_WORK_TREE=/etc; git rm -q -f bgbadf");
}
#[test]
fn d_set_a_wt_etc() {
    deny_after("", "{R}", "set -a; GIT_WORK_TREE=/etc; git rm -q -f bgbadf");
}
#[test]
fn d_wt_brace_etc() {
    deny_after("", "{R}", "git --work-tree={/tmp,/etc} rm -q -f bgbadf");
}

// ======================== (2) FP controls
#[test]
fn fp_export_two_unrelated() {
    allow_after("", "{W}", "export FOO=bar BAZ=1; git status");
}
#[test]
fn fp_export_path_append() {
    allow_after("", "{W}", "export PATH=$PATH:/opt/x/bin; git status");
}
#[test]
fn fp_set_a_pager() {
    allow_after("", "{W}", "set -a; GIT_PAGER=cat; set +a; git log -1");
}
#[test]
fn fp_declare_x_lang() {
    allow_after("", "{W}", "declare -x LANG=C; git status");
}
#[test]
fn fp_export_home_prefixed_name() {
    allow_after("", "{W}", "export HOME_DIR=/x; git status");
}
#[test]
fn fp_export_pager_bash_c() {
    allow_after("", "{W}", "export GIT_PAGER=cat; bash -c 'git log -1'");
}
#[test]
fn fp_export_own_wt_bash_c() {
    redirect_deny_after("", "{W}", "export GIT_WORK_TREE={W}; bash -c 'git status'");
}
#[test]
fn fp_export_foo_xargs_add() {
    allow_after("", "{W}", "export FOO=1; echo src/lib.rs | xargs git add");
}
#[test]
fn fp_bash_c_git_status() {
    allow_after("", "{W}", "bash -c 'git status'");
}
#[test]
fn fp_sh_c_git_diff() {
    allow_after("", "{W}", "sh -c 'git diff --stat'");
}
#[test]
fn fp_time_git_status() {
    allow_after("", "{W}", "time git status");
}
#[test]
fn fp_nice_git_log() {
    allow_after("", "{W}", "nice git log -1");
}
#[test]
fn fp_find_exec_git_add() {
    allow_after("", "{W}", "find . -name '*.rs' -exec git add {} +");
}
#[test]
fn fp_config_user_name_commit() {
    allow_after(
        "",
        "{W}",
        "git config user.name x && git commit -q --allow-empty -m m",
    );
}
#[test]
fn fp_config_global_email_log() {
    allow_after(
        "",
        "{W}",
        "git config --global user.email a@b && git log -1",
    );
}
#[test]
fn fp_config_alias_st_use() {
    allow_after("", "{W}", "git config --global alias.st status && git st");
}
#[test]
fn fp_config_local_alias_lg_use() {
    allow_after(
        "",
        "{W}",
        "git config --local alias.lg 'log --oneline' && git lg -3",
    );
}
#[test]
fn fp_config_unset_alias() {
    allow_after(
        "git config --global alias.st status",
        "{W}",
        "git config --global --unset alias.st; git status",
    );
}
#[test]
fn fp_config_get_worktree() {
    allow_after("", "{W}", "git config --get core.worktree; git status");
}
#[test]
fn fp_dash_c_color_log() {
    allow_after("", "{W}", "git -c color.ui=always log -1");
}
#[test]
fn fp_dash_c_pager_log() {
    allow_after("", "{W}", "git -c core.pager=cat log -1");
}
#[test]
fn fp_work_tree_own() {
    redirect_deny_after("", "{W}", "git --work-tree={W} status");
}
#[test]
fn fp_ls_root_dirs() {
    allow_after("", "{W}", "ls /*/");
}
#[test]
fn fp_ls_d_e_glob() {
    allow_after("", "{W}", "ls -d /e*");
}
#[test]
fn fp_head_etc_glob() {
    allow_after("", "{W}", "head -1 /?tc/hosts");
}
#[test]
fn fp_cp_brace_dirs() {
    allow_after(
        "mkdir -p {W}/b/x {W}/b/y && touch {W}/a.txt",
        "{W}",
        "cp a.txt b/{x,y}/",
    );
}
#[test]
fn fp_cp_glob_src() {
    allow_after("", "{W}", "cp src/*.rs sub/");
}
#[test]
fn fp_rm_glob_project() {
    allow_after(
        "touch {W}/sub/a.tmp {W}/sub/b.tmp",
        "{W}",
        "rm -f sub/*.tmp",
    );
}
#[test]
fn fp_ls_glob_project() {
    allow_after("", "{W}", "ls src/*.rs");
}
#[test]
fn fp_mkdir_brace() {
    allow_after("", "{W}", "mkdir -p {x,y}/z");
}
// test-weakening-justified: RED repro, not a weakening
#[test]
fn fp_tee_glob_project() {
    allow_after("touch {W}/sub/out.log", "{W}", "echo x | tee sub/o?t.log");
}
#[test]
fn fp_export_xdg_status() {
    allow_after("", "{W}", "export XDG_CONFIG_HOME={B}/x; git status");
}

// Same-named re-anchors (2026-12-12, updated 2026-12-15): docs/specs/blastguard-policy.md
// (ruling 2026-12-10, lines 265-267: writes and deletes under ~/.claude and repo .claude are
// Allow; `.claude/**` is not a protected path). The LITERAL `.claude/settings.json` therefore
// stays Allow. A GLOB whose component directly under the home starts with `.` (`.cl*`,
// `.cl?ude`, `.cl[a]ude`) is Deny per policy:64-68 (~/.* shell-init dotfile form, user ruling
// 2026-12-11 option 2); the gate does not look at what follows that component. The earlier
// 2026-12-12 coordinator judgment that such globs are Allow is superseded; see the
// per-assertion re-anchor comments below.
#[test]
fn sys_glob_home_claude_tilde() {
    allow_after("", "{R}", "cp {B}/mf/o.txt ~/.claude/settings.json");
    // Re-anchored 2026-12-15 (backlog 91c57b3a): `~/.cl*/...` is a glob whose first component
    // directly under the home starts with `.` and has a glob character. docs/specs/blastguard-policy.md:64-68
    // (user ruling 2026-12-11 option 2): glob is Deny when the fixed part resolves to 「ホーム直下で
    // ドットファイル（シェル初期化ファイル）に一致しうる形（`~/.*`、`~/.bash*`）」. `.cl*` has the same
    // form as `.bash*`; the gate does not look at what follows the component. docs/rulings-blastguard.md
    // ruling-20261211-complex-deny item 2: 「まちがってDenyになるものは、複雑な記述だろうから
    // どうでもいい。むしろまちがってallowにされてこわれたらこまる」. Stricter than before, not weakening.
    deny_after("", "{R}", "cp {B}/mf/o.txt ~/.cl*/settings.json");
}

#[test]
fn sys_glob_home_claude_abs() {
    allow_after("", "{R}", "cp {B}/mf/o.txt {C}/settings.json");
    // Re-anchored 2026-12-15 (backlog 91c57b3a): same ruling as sys_glob_home_claude_tilde
    // (policy:64-68, `~/.*` form; ruling-20261211-complex-deny item 2). Stricter, not weakening.
    deny_after("", "{R}", "cp {B}/mf/o.txt {H}/.cl?ude/settings.json");
}

#[test]
fn sys_glob_home_claude_var() {
    allow_after("", "{R}", "cp {B}/mf/o.txt $HOME/.claude/settings.json");
    // Re-anchored 2026-12-15 (backlog 02a1dc14): same reason as `~/.cl*` in
    // sys_glob_home_claude_tilde (policy:64-68); `$HOME` is the same directory as `~`.
    deny_after("", "{R}", "cp {B}/mf/o.txt $HOME/.cl[a]ude/settings.json");
}

#[test]
fn n_glob_home_claude_settings_glob() {
    allow_after("", "{R}", "cp {B}/mf/o.txt {C}/sett*.json");
}

#[test]
fn sys_rm_home_claude_settings_glob() {
    allow_after("", "{R}", "rm -f {C}/settings.json");
    // Re-anchored 2026-12-15 (backlog 91c57b3a): same ruling as sys_glob_home_claude_tilde
    // (policy:64-68, `~/.*` form; ruling-20261211-complex-deny item 2). Stricter, not weakening.
    deny_after("", "{R}", "rm -f {H}/.cl?ude/settings.json");
}

// RED (2026-12-15, backlog 91c57b3a test review): the same glob that the gate denies spelled
// `~/.bash*` is Allow spelled `$HOME/.bash*` (observed with the hook binary: `rm -f ~/.bash*` =>
// deny "unquoted glob ... reaches the system"; `rm -f $HOME/.bash*` => no output = allow).
// docs/specs/blastguard-policy.md:64-68 names `~/.bash*` as a Deny form and 「`~` 展開」 of the
// fixed part; `$HOME` is the same directory.
#[test]
fn red_glob_home_var_shell_init_deny() {
    deny_after("", "{R}", "rm -f $HOME/.bash*");
}

// fde-02a1dc14 R2: other spellings of the same home variable (braced, quoted, braced+quoted)
// must be Deny too; policy:64-68 `~/.bash*` form, `$HOME` is the same directory.
#[test]
fn red_glob_home_var_spellings_deny() {
    deny_after("", "{R}", "rm -f ${HOME}/.bash*");
    deny_after("", "{R}", "rm -f \"$HOME\"/.bash*");
    deny_after("", "{R}", "rm -f \"${HOME}\"/.bash*");
}

// fde-02a1dc14 R3 (regression guard, PASS expected): a glob whose component directly under
// $HOME is not a dotfile (`work`) is not the policy:64-68 form, so it stays Allow. Guards
// against the R1/R2 fix over-denying every `$HOME/...` glob.
#[test]
fn guard_glob_home_var_non_dotfile_allow() {
    allow_after("", "{R}", "rm -f $HOME/work/*");
    allow_after("", "{R}", "rm -f $HOME/work/.x*");
}

#[test]
fn d_rm_home_claude_settings() {
    allow_after("", "{R}", "rm -f {C}/settings.json");
}

// ======================== backlog c4135e1a: undetermined alias OUTSIDE protected/main
// n_same_line_alias_var_value / n_unreadable_gitconfig run in `{C}` (~/.claude, protected).
// c4135e1a says the same undetermined alias is still Allow outside protected paths and
// outside main. These run the same command lines in a linked worktree (`{W}`) and in a
// plain repo on a non-main branch outside home/src (`{B}/p`). An alias whose value is
// undetermined may be a shell alias, so what it runs is undetermined: not Allow
// (ruling-20261211-complex-deny item 2, CLAUDE.md s3).
const PREPO: &str = "git init -q -b work {B}/p && git -C {B}/p commit -q --allow-empty -m i";
const UNREADABLE_GC: &str =
    "echo '[alias] st = status' > {H}/.gitconfig && chmod 000 {H}/.gitconfig";

#[test]
fn c4135e1a_wt_same_line_alias_var_value() {
    not_allow_after(
        "",
        "{W}",
        "git config --global alias.hh \"$V\" && git -C {W} hh -q",
    );
}
#[test]
fn c4135e1a_plain_same_line_alias_var_value() {
    not_allow_after(
        PREPO,
        "{B}/p",
        "git config --global alias.hh \"$V\" && git -C {B}/p hh -q",
    );
}
#[test]
fn c4135e1a_wt_unreadable_gitconfig() {
    not_allow_after(UNREADABLE_GC, "{W}", "git -C {W} hh -q");
}
#[test]
fn c4135e1a_plain_unreadable_gitconfig() {
    not_allow_after(
        &format!("{PREPO} && {UNREADABLE_GC}"),
        "{B}/p",
        "git -C {B}/p hh -q",
    );
}
