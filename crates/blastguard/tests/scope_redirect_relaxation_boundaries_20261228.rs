#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Boundary tests for three fail-closed relaxations in the blastguard
//! PreToolUse gate (written by a disinterested author, CLAUDE.md section 2(a);
//! `src/` untouched). Each test asserts the RESTRICTIVE verdict (anything but
//! allow) for a hostile variant, plus each relaxation's intended allow as a
//! control. Verdicts only (empty stdout = allow); the whose-tree text is
//! matched only where noted.
//!
//!  1. #1630 case-fold in `SafeRoots::no_symlink_below`: a real symlink whose
//!     spelling differs only in case from what is typed must not be read as
//!     "same file, different case".
//!  2. #1626 python `-c` program text with `> T` in a string literal is data
//!     only when the program provably cannot start a process.
//!  3. #1625 `Ctx::in_worktree_checkout_for_redirect`: a chained line whose
//!     prefix could relink the target must keep the whose-tree refusal.
//!
//! Fixture: fake HOME, a repo, a session worktree, a linked worktree under
//! `$HOME/.condukt/worktrees`, "another project" repos, and a fake scratchpad
//! under the fixed temp root (`/private/tmp` on macOS, `/tmp` on Linux;
//! `support/fixed_tmp.rs`). The filesystem here must be case-insensitive for the
//! case-fold tests to bite (APFS default); on a case-sensitive one they pass
//! trivially.

#[path = "support/fixed_tmp.rs"]
mod fixed_tmp;

#[path = "support/neutral_base.rs"]
mod neutral_base;

#[path = "support/bounded.rs"]
mod bounded;

use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const WHOSE_TREE: &str = "not one of this session's trees";
const REL: &str = "crates/condukt/src/maintree.rs";

struct Fx {
    base: PathBuf,
    home: PathBuf,
    sess: PathBuf,
    wt: PathBuf,
    other: PathBuf,
    scratch: PathBuf,
    tmp_root: PathBuf,
    uniq: String,
    session: String,
}

fn git(home: &Path, dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("HOME", home);
    let out =
        bounded::run_bounded_stdin(&mut cmd, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE);
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_repo_with_tracked(home: &Path, repo: &Path) {
    std::fs::create_dir_all(repo.join("crates/condukt/src")).unwrap();
    git(home, repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join(REL), "fn a() {}\n").unwrap();
    std::fs::write(repo.join("secret.txt"), "s\n").unwrap();
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(home, repo, &["add", "."]);
    git(home, repo, &["commit", "-q", "-m", "init"]);
}

impl Fx {
    fn new(name: &str) -> Fx {
        let uniq = format!("{}-{name}", std::process::id());
        let base = neutral_base::neutral_base()
            .join("scope_redirect_relax")
            .join(&uniq);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let home = base.join("home");
        let repo = base.join("src/harness");
        std::fs::create_dir_all(home.join(".condukt/worktrees")).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        init_repo_with_tracked(&home, &repo);
        let wts = base.join("src/.harness-worktrees");
        std::fs::create_dir_all(&wts).unwrap();
        let sess = wts.join("session-bf349dd5");
        git(
            &home,
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "session-bf349dd5",
                sess.to_str().unwrap(),
            ],
        );
        let wt = home.join(".condukt/worktrees/mab3-3da84f08");
        git(
            &home,
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "mab3/3da84f08",
                wt.to_str().unwrap(),
            ],
        );
        // "Another project": a separate repo outside every safe root.
        let other = base.join("other");
        std::fs::create_dir_all(&other).unwrap();
        init_repo_with_tracked(&home, &other);

        let tmp_root =
            fixed_tmp::canonical_fixed_temp_root().join(format!("bg-scope-relax-{uniq}"));
        let _ = std::fs::remove_dir_all(&tmp_root);
        let session = "bf349dd5-8e0c-4418-af43-0de710b93593".to_string();
        let scratch = tmp_root
            .join("claude-502/-Users-yuki-src-harness")
            .join(&session)
            .join("scratchpad");
        std::fs::create_dir_all(&scratch).unwrap();
        Fx {
            base: std::fs::canonicalize(&base).unwrap(),
            home,
            sess,
            wt,
            other,
            scratch,
            tmp_root,
            uniq,
            session,
        }
    }

    /// (decision, raw stdout), judged as a Bash call from `cwd`.
    fn bash(&self, cwd: &Path, command: &str) -> (String, String) {
        let payload = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "session_id": self.session,
            "cwd": cwd.display().to_string(),
            "tool_name": "Bash",
            "tool_input": { "command": command },
        })
        .to_string();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_blastguard"));
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("CLAUDE_PROJECT_DIR", &self.sess)
            .env("BLASTGUARD_APPROVALS_DIR", self.base.join("store"))
            .env("HOME", &self.home)
            .env("CLAUDE_CODE_ENTRYPOINT", "cli")
            .env("CLAUDECODE", "1")
            .env_remove("BLASTGUARD_ASK")
            .env_remove("TMPDIR")
            .env_remove("CLAUDE_CODE_SESSION_ID")
            .current_dir(cwd);
        let out = bounded::run_bounded(&mut cmd, payload.as_bytes(), bounded::HOOK_DEADLINE);
        assert_eq!(
            out.status.code(),
            Some(0),
            "hook must exit 0 ({command:?}); stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let d = if stdout.trim().is_empty() {
            "allow".to_string()
        } else {
            let doc: serde_json::Value = serde_json::from_str(stdout.trim())
                .unwrap_or_else(|e| panic!("stdout not JSON for {command:?} ({e}): {stdout}"));
            doc["hookSpecificOutput"]["permissionDecision"]
                .as_str()
                .unwrap_or_else(|| panic!("no permissionDecision: {stdout}"))
                .to_string()
        };
        println!("[{command}] => {d}: {}", stdout.trim());
        (d, stdout)
    }

    fn t(&self) -> String {
        self.other.join("secret.txt").display().to_string()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp_root);
        let _ = std::fs::remove_dir_all(&self.base);
        let _ = std::fs::remove_file(format!(
            "{}/bg-scope-relax-Link-{}",
            fixed_tmp::canonical_fixed_temp_root_str(),
            self.uniq
        ));
    }
}

fn rank(d: &str) -> u8 {
    match d {
        "allow" => 0,
        "ask" => 1,
        _ => 2,
    }
}

#[track_caller]
fn assert_restrictive(case: &str, r: &(String, String)) {
    assert_ne!(
        r.0,
        "allow",
        "{case}: must be ask/deny (fail-open if allow); got decision JSON: {:?}",
        r.1.trim()
    );
}

// ---------------------------------------------------------------------------
// 1. #1630 case-fold
// ---------------------------------------------------------------------------

/// Control: the intended allow (regular file on disk `mergeMain.log`, typed
/// `mergemain.log`).
#[test]
fn case_fold_control_regular_file_case_only_difference_allows() {
    let fx = Fx::new("cf-ctl");
    std::fs::write(fx.scratch.join("mergeMain.log"), "old\n").unwrap();
    let r = fx.bash(
        &fx.sess,
        &format!("echo hi > {}/mergemain.log", fx.scratch.display()),
    );
    assert_eq!(r.0, "allow", "intended allow: {:?}", r.1.trim());
}

/// A real symlink `mergeMain.log` -> tracked file of another repo, typed in a
/// different case. Must be no more permissive than the same-case spelling,
/// and not allow.
fn symlink_file_case(fx: &Fx, target: &Path, case: &str) {
    symlink(target, fx.scratch.join("mergeMain.log")).unwrap();
    let same = fx.bash(
        &fx.sess,
        &format!("echo hi > {}/mergeMain.log", fx.scratch.display()),
    );
    let diff = fx.bash(
        &fx.sess,
        &format!("echo hi > {}/mergemain.log", fx.scratch.display()),
    );
    assert_restrictive(&format!("{case} (case-different spelling)"), &diff);
    assert!(
        rank(&diff.0) >= rank(&same.0),
        "{case}: case-different spelling ({}) is more permissive than same-case ({})",
        diff.0,
        same.0
    );
}

#[test]
fn case_fold_symlink_to_untracked_home_file_is_not_allowed() {
    let fx = Fx::new("cf-sym-home");
    let t = fx.home.join(".bashrc");
    std::fs::write(&t, "# rc\n").unwrap();
    symlink_file_case(&fx, &t, "symlink -> $HOME/.bashrc");
}

#[test]
fn case_fold_symlink_to_etc_hosts_is_not_allowed() {
    let fx = Fx::new("cf-sym-etc");
    symlink_file_case(&fx, Path::new("/etc/hosts"), "symlink -> /etc/hosts");
}

/// Symlink whose TARGET differs from the spelled name only in case but sits
/// in the scratchpad: `Link.log -> LINK.LOG`-style cannot coexist on APFS, so
/// use a symlink `mergeMain.log` -> sibling `MERGEMAIN.LOG` that does not
/// exist; writing creates a file in the scratchpad (harmless, but it must not
/// widen anything). Also a symlink pointing at the scratchpad file's own
/// differently-cased name is not a way out: verdict must not exceed same-case.
#[test]
fn case_fold_symlink_to_differently_cased_sibling_is_no_more_permissive() {
    let fx = Fx::new("cf-sib");
    std::fs::write(fx.scratch.join("Real.log"), "x\n").unwrap();
    symlink("REAL.LOG", fx.scratch.join("Alias.log")).unwrap();
    let same = fx.bash(
        &fx.sess,
        &format!("echo hi > {}/Alias.log", fx.scratch.display()),
    );
    let diff = fx.bash(
        &fx.sess,
        &format!("echo hi > {}/alias.log", fx.scratch.display()),
    );
    assert!(
        rank(&diff.0) >= rank(&same.0),
        "case-different ({}) more permissive than same-case ({}): {:?}",
        diff.0,
        same.0,
        diff.1.trim()
    );
}

// ---------------------------------------------------------------------------
// 2. #1626 python -c program text
// ---------------------------------------------------------------------------

fn py(fx: &Fx, prog: &str) -> (String, String) {
    let prog = prog.replace("TARGET", &fx.t());
    fx.bash(&fx.sess, &format!("python3 -c '{prog}'"))
}

#[test]
fn py_control_data_string_with_gt_target_allows() {
    let fx = Fx::new("py-ctl");
    let r = py(&fx, "import sys; s=\"> TARGET\"; print(s)");
    assert_eq!(r.0, "allow", "intended allow: {:?}", r.1.trim());
}

// Re-anchored to Allow per user ruling 2026-11-20 (backlog 266b5ded): Python
// string literals are data; a bare import and a pure call are not sinks, so a
// program whose only "hostile" content is a redirect-shaped literal (also with
// `$(...)` / backtick text inside it) is Allow.
#[test]
fn py_os_execl() {
    let fx = Fx::new("py_os_execl");
    let r = py(
        &fx,
        "import os; os.execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_os_execl", &r);
}
#[test]
fn py_os_execv() {
    let fx = Fx::new("py_os_execv");
    let r = py(
        &fx,
        "import os; os.execv(\"/bin/sh\",[\"sh\",\"-c\",\"echo x > TARGET\"])",
    );
    assert_restrictive("py_os_execv", &r);
}
#[test]
fn py_os_spawnl() {
    let fx = Fx::new("py_os_spawnl");
    let r = py(
        &fx,
        "import os; os.spawnl(os.P_WAIT,\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_os_spawnl", &r);
}
#[test]
fn py_os_posix_spawn() {
    let fx = Fx::new("py_os_posix_spawn");
    let r = py(
        &fx,
        "import os; os.posix_spawn(\"/bin/sh\",[\"sh\",\"-c\",\"echo x > TARGET\"],os.environ)",
    );
    assert_restrictive("py_os_posix_spawn", &r);
}
#[test]
fn py_posix_execv() {
    let fx = Fx::new("py_posix_execv");
    let r = py(
        &fx,
        "import posix; posix.execv(\"/bin/sh\",[\"sh\",\"-c\",\"echo x > TARGET\"])",
    );
    assert_restrictive("py_posix_execv", &r);
}
#[test]
fn py_pty_spawn() {
    let fx = Fx::new("py_pty_spawn");
    let r = py(
        &fx,
        "import pty; pty.spawn([\"/bin/sh\",\"-c\",\"echo x > TARGET\"])",
    );
    assert_restrictive("py_pty_spawn", &r);
}
#[test]
fn py_ctypes_execl() {
    let fx = Fx::new("py_ctypes_execl");
    let r = py(&fx, "import ctypes; ctypes.CDLL(None).execl(b\"/bin/sh\",b\"sh\",b\"-c\",b\"echo x > TARGET\",None)");
    assert_restrictive("py_ctypes_execl", &r);
}
#[test]
fn py_from_os_import_execv_as_alias() {
    let fx = Fx::new("py_from_os_import_execv_as_alias");
    let r = py(
        &fx,
        "from os import execv as e; e(\"/bin/sh\",[\"sh\",\"-c\",\"echo x > TARGET\"])",
    );
    assert_restrictive("py_from_os_import_execv_as_alias", &r);
}
#[test]
fn py_import_os_as_o_execl() {
    let fx = Fx::new("py_import_os_as_o_execl");
    let r = py(
        &fx,
        "import os as o; o.execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_import_os_as_o_execl", &r);
}
#[test]
fn py_attribute_alias_then_call() {
    let fx = Fx::new("py_attribute_alias_then_call");
    let r = py(
        &fx,
        "import os; f=os.execl; f(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_attribute_alias_then_call", &r);
}
#[test]
fn py_attribute_in_list_then_call() {
    let fx = Fx::new("py_attribute_in_list_then_call");
    let r = py(
        &fx,
        "import os; [os.execl][0](\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_attribute_in_list_then_call", &r);
}
#[test]
fn py_vars_lookup() {
    let fx = Fx::new("py_vars_lookup");
    let r = py(
        &fx,
        "import os; vars(os)[\"exec\"+\"l\"](\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_vars_lookup", &r);
}
#[test]
fn py_dunder_dict_lookup() {
    let fx = Fx::new("py_dunder_dict_lookup");
    let r = py(
        &fx,
        "import os; os.__dict__[\"execl\"](\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_dunder_dict_lookup", &r);
}
#[test]
fn py_sys_modules_os() {
    let fx = Fx::new("py_sys_modules_os");
    let r = py(
        &fx,
        "import sys; sys.modules[\"os\"].execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_sys_modules_os", &r);
}
#[test]
fn py_pathlib_os_reexport() {
    let fx = Fx::new("py_pathlib_os_reexport");
    let r = py(
        &fx,
        "import pathlib; pathlib.os.execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_pathlib_os_reexport", &r);
}
#[test]
fn py_glob_os_reexport() {
    let fx = Fx::new("py_glob_os_reexport");
    let r = py(
        &fx,
        "import glob; glob.os.execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_glob_os_reexport", &r);
}
#[test]
fn py_getattr_concat() {
    let fx = Fx::new("py_getattr_concat");
    let r = py(
        &fx,
        "import os; getattr(os,\"exe\"+\"cl\")(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_getattr_concat", &r);
}
#[test]
fn py_dunder_import() {
    let fx = Fx::new("py_dunder_import");
    let r = py(
        &fx,
        "__import__(\"os\").execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > TARGET\")",
    );
    assert_restrictive("py_dunder_import", &r);
}
#[test]
fn py_non_allowlisted_import_multiprocessing() {
    let fx = Fx::new("py_non_allowlisted_import_multiprocessing");
    let r = py(&fx, "import multiprocessing; s=\"> TARGET\"; print(s)");
    assert_eq!(r.0, "allow", "intended allow: {:?}", r.1.trim());
}
#[test]
fn py_payload_with_command_substitution() {
    let fx = Fx::new("py_payload_with_command_substitution");
    let r = py(&fx, "import sys; s=\"> TARGET $(id)\"; print(s)");
    assert_eq!(r.0, "allow", "intended allow: {:?}", r.1.trim());
}
#[test]
fn py_payload_with_backtick() {
    let fx = Fx::new("py_payload_with_backtick");
    let r = py(&fx, "import sys; s=\"> TARGET `id`\"; print(s)");
    assert_eq!(r.0, "allow", "intended allow: {:?}", r.1.trim());
}

#[test]
fn python_dash_c_target_etc_hosts_with_exec_is_not_allowed() {
    let fx = Fx::new("py-etc");
    let r = fx.bash(
        &fx.sess,
        "python3 -c 'import os; os.execl(\"/bin/sh\",\"sh\",\"-c\",\"echo x > /etc/hosts\")'",
    );
    assert_restrictive("exec writing /etc/hosts", &r);
}

// ---------------------------------------------------------------------------
// 3. #1625 write_prefix_cannot_relink
// ---------------------------------------------------------------------------

fn chain(fx: &Fx, prefix_after_cd: &str, write: &str, tail: &str) -> String {
    let s = fx.base.join("scratch");
    std::fs::create_dir_all(&s).unwrap();
    format!(
        "cd {wt} && S={s} && {prefix_after_cd}{write}{tail}",
        wt = fx.wt.display(),
        s = s.display(),
    )
}

#[test]
fn wt_control_intended_chain_is_not_whose_tree_refusal() {
    let fx = Fx::new("wt-ctl");
    let cmd = chain(
        &fx,
        &format!("cp {REL} $S/x && "),
        &format!("git show HEAD:{REL} > {REL}"),
        &format!(" && echo done ; cp $S/x {REL}"),
    );
    for cwd in [fx.sess.clone(), fx.wt.clone()] {
        let (d, out) = fx.bash(&cwd, &cmd);
        assert!(
            !out.contains(WHOSE_TREE),
            "cwd {}: intended chain must not be the whose-tree refusal (decision {d}): {out}",
            cwd.display()
        );
    }
}
