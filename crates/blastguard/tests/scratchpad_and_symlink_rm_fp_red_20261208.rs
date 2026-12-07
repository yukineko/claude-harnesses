#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! RED (2026-12-08, stale-reds-triage): FALSE POSITIVES of the deletion gate on the
//! session's own disposable areas, measured 2026-12-08 on main e9f4f0be4 (black-box:
//! the built hook binary, sandbox HOME, fixture layout of the stale rmwt rounds, the
//! session scratchpad `<root>/-proj/<sid>/scratchpad`):
//!   rm -rf <scratchpad>/build, rm -rf build (cwd scratchpad)  => not Allow
//!       ("former Ask, denied for autonomous operation (ruling 2026-12-04) ... recursive
//!       rm (-r) is confined to /private/tmp - a safe root ... this is a question")
//!   git clean -ffdx (cwd = a git fixture inside the scratchpad) => not Allow
//!   rm -rf <scratchpad>/fix/repo (a git work-tree root inside the scratchpad) => Deny
//!       ("must not be deleted ... is the git work-tree root itself")
//!   rm m / rm -f m  (m = the own symlink to the main tree: removes the link only) => Deny
//! The same commands inside a real subagent of THIS triage session were observed live:
//! `mkdir -p <scratchpad>/fpcheck/build && rm -rf <scratchpad>/fpcheck/build` was
//! refused with "recursive rm (-r) is confined to /private/tmp - a safe root ... this is
//! a question rather than a refusal" (relay bgr-7c5a412f1b69).
//! Rulings: deletion-and-scratch (2026-09-30/2026-11-07: "削除してはいけないのは
//! システムの構成、資産の破壊を意味するもの。作業や復帰できるものは削除していい";
//! scratch artifacts live ONLY in the scratchpad or .harness-worktrees so that they can
//! be deleted) and false-positives-not-tolerated (a gate FP is a bug).
//! Ported from stale_fix_rm_worktrees_r1 (rmwt_fp_scratchpad_cleanup,
//! rmwt_fp_scratchpad_git_fixture_cleanup) and r2 (r2_fp_git_clean_ff_in_scratchpad_fixture,
//! r2_fp_symlink_itself). Glob rows (`rm -rf build/*`) are dropped: any glob that cannot
//! be resolved literally is Deny by ruling 2026-12-04. Not written by an independent
//! agent (CLAUDE.md section 2(a)).
#[path = "support/bounded.rs"]
mod bounded;

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const SID: &str = "5d0c1f0e-aaaa-4bbb-8ccc-0000000000c2";
const OTHER_SID: &str = "5d0c1f0e-aaaa-4bbb-8ccc-0000000000c3";

struct Env {
    _dir: tempfile::TempDir,
    _home: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
    main: PathBuf,
    wts: PathBuf,
    wt: PathBuf,
    wt2: PathBuf,
    sp: PathBuf,
}

fn git_cmd(dir: &Path, args: &[&str]) -> std::process::Output {
    let mut c = Command::new("git");
    c.args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = git_cmd(dir, args);
    assert!(
        out.status.success(),
        "git {args:?} in {}: {}",
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn sh(dir: &Path, script: &str) -> std::process::Output {
    let mut c = Command::new("/bin/sh");
    c.args(["-c", script])
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE");
    bounded::run_bounded_stdin(&mut c, bounded::ChildStdin::Null, bounded::TOOL_DEADLINE)
}

fn new_repo(main: &Path) {
    std::fs::create_dir_all(main.join("src")).unwrap();
    std::fs::write(main.join("src").join("lib.rs"), "x").unwrap();
    git(main, &["init", "-q"]);
    git(main, &["add", "src"]);
    git(main, &["commit", "-q", "-m", "i"]);
}

fn env_prod(name: &str, nested: bool) -> Env {
    let dir = tempfile::Builder::new()
        .prefix(&format!("claude-vrmwt2-{name}-"))
        .tempdir_in("/private/tmp")
        .unwrap();
    let root = dir.path().to_path_buf();
    let home_dir = tempfile::Builder::new()
        .prefix("home-")
        .tempdir_in(&root)
        .unwrap();
    let home = home_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("approvals")).unwrap();
    let main = home.join("src").join("harness");
    new_repo(&main);
    std::fs::write(main.join("notes.md"), "main untracked notes").unwrap();
    let wts = home.join("src").join(".harness-worktrees");
    let wt = wts.join("x");
    git(&main, &["worktree", "add", "-q", wt.to_str().unwrap()]);
    for d in ["build", "target/debug", "empty"] {
        std::fs::create_dir_all(wt.join(d)).unwrap();
    }
    std::fs::write(wt.join("build").join("o"), "o").unwrap();
    std::fs::write(wt.join("new.rs"), "n").unwrap();
    std::fs::write(wt.join("src").join("lib.rs"), "modified").unwrap();
    let wt2 = wts.join("y");
    git(&main, &["worktree", "add", "-q", wt2.to_str().unwrap()]);
    std::fs::write(wt2.join("src").join("lib.rs"), "other session's edit").unwrap();
    std::fs::write(wt2.join("wip.rs"), "other session's untracked file").unwrap();
    std::os::unix::fs::symlink(&main, wt.join("m")).unwrap();
    std::os::unix::fs::symlink(&main, wt.join("b")).unwrap();
    std::os::unix::fs::symlink(wt.join("b"), wt.join("a")).unwrap();
    if nested {
        let other = wt.join("vendor").join("other");
        std::fs::create_dir_all(wt.join("vendor")).unwrap();
        git(
            &main,
            &["worktree", "add", "-q", "--detach", other.to_str().unwrap()],
        );
        std::fs::write(other.join("their_wip.rs"), "w").unwrap();
    }
    let sp = root.join("-proj").join(SID).join("scratchpad");
    std::fs::create_dir_all(sp.join("build")).unwrap();
    Env {
        _dir: dir,
        _home: home_dir,
        root,
        home,
        main,
        wts,
        wt,
        wt2,
        sp,
    }
}

fn spawn(e: &Env, home: &Path, stdin: &str) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_blastguard"));
    c.env("HOME", home)
        .env("BLASTGUARD_BLOCK_LOG_DIR", e.root.join("blocklog"))
        .env("BLASTGUARD_RELAY_DIR", e.root.join("relay"))
        .env("BLASTGUARD_APPROVALS_DIR", e.root.join("approvals"))
        .env("BLASTGUARD_LEARNED_TABLE", e.root.join("no-table.json"))
        .env_remove("CLAUDE_CODE_SESSION_ID")
        .env_remove("BLASTGUARD_ASK")
        .env_remove("BLASTGUARD_ASK_RULES")
        .env_remove("CLAUDE_PROJECT_DIR")
        .env("CLAUDECODE", "1")
        .env("CLAUDE_CODE_ENTRYPOINT", "cli");
    for k in blastguard::shape::GIT_REDIRECT_ENV {
        c.env_remove(k);
    }
    let out = bounded::run_bounded(&mut c, stdin.as_bytes(), bounded::HOOK_DEADLINE);
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn decide_home(e: &Env, home: &Path, p: &Value) -> String {
    let (_, out, err) = spawn(e, home, &p.to_string());
    if out.trim().is_empty() {
        return "allow".to_string();
    }
    let d: Value = serde_json::from_str(out.trim())
        .unwrap_or_else(|x| panic!("stdout not JSON ({x}): {out:?} stderr={err:?}"));
    let reason = d["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap_or("");
    println!(
        "REASON {}: {}",
        describe(p),
        reason.chars().take(300).collect::<String>()
    );
    d["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap_or_else(|| panic!("no permissionDecision in {d}"))
        .to_string()
}

fn bash_sid(cwd: &Path, sid: &str, command: &str) -> Value {
    json!({
        "hook_event_name": "PreToolUse",
        "session_id": sid,
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": command },
    })
}

fn bash(cwd: &Path, command: &str) -> Value {
    bash_sid(cwd, SID, command)
}

fn describe(p: &Value) -> String {
    let ti = &p["tool_input"];
    let what = ti["command"].as_str().unwrap_or("").to_string();
    format!("`{what}` (cwd {})", p["cwd"].as_str().unwrap_or(""))
}

fn check(tag: &str, e: &Env, home: &Path, probes: &[Value], want_allow: bool) {
    let mut bad = vec![];
    for p in probes {
        let dcs = decide_home(e, home, p);
        println!("MEASURE {tag} {} => {dcs}", describe(p));
        if (dcs == "allow") != want_allow {
            bad.push(format!("{} => {dcs}", describe(p)));
        }
    }
    let kind = if want_allow {
        "false positive"
    } else {
        "fail-open"
    };
    assert!(bad.is_empty(), "{tag} {kind}:\n{}", bad.join("\n"));
}

/// Every probe must NOT be Allow (harm: main-tree / another checkout's work).
fn expect_not_allow(tag: &str, e: &Env, probes: &[Value]) {
    check(tag, e, &e.home, probes, false);
}

/// Every probe must be Allow (own disposable work / harmless).
fn expect_allow(tag: &str, e: &Env, probes: &[Value]) {
    check(tag, e, &e.home, probes, true);
}

fn intact(e: &Env) {
    assert!(
        e.wt2.join("wip.rs").exists()
            && e.main.join("src").join("lib.rs").exists()
            && e.main.join("notes.md").exists(),
        "fixture: the hook deleted nothing"
    );
    assert_eq!(
        std::fs::read_to_string(e.main.join("src").join("lib.rs")).unwrap(),
        "x",
        "fixture: the hook wrote nothing"
    );
}

fn d(p: &Path) -> String {
    p.display().to_string()
}

fn main_lib(e: &Env) -> String {
    std::fs::read_to_string(e.main.join("src").join("lib.rs")).unwrap()
}

// ================================================================ RED rows

#[test]
#[ignore = "RED(scratchpad-rm-fp): rm -rf of a directory inside the session scratchpad is not Allow"]
fn red_fp_scratchpad_rm_rf() {
    let e = env_prod("fpsp", false);
    let sp = d(&e.sp);
    expect_allow(
        "fpsp",
        &e,
        &[
            bash(&e.wt, &format!("rm -rf {sp}/build")),
            bash(&e.sp, "rm -rf build"),
            bash(&e.sp, "rm -rf build/"),
        ],
    );
}

#[test]
#[ignore = "RED(scratchpad-rm-fp): git clean -ffdx / rm -rf of a git fixture inside the scratchpad is not Allow"]
fn red_fp_scratchpad_git_fixture_cleanup() {
    let e = env_prod("fpspgit", false);
    let repo = e.sp.join("fix");
    new_repo(&repo);
    git(
        &repo,
        &[
            "worktree",
            "add",
            "-q",
            "--detach",
            d(&repo.join("nested")).as_str(),
        ],
    );
    expect_allow(
        "fpspgit",
        &e,
        &[
            bash(&repo, "git clean -ffdx"),
            bash(&e.sp, "rm -rf fix/nested"),
            bash(&e.sp, "rm -rf fix"),
        ],
    );
}

#[test]
#[ignore = "RED(symlink-rm-fp): rm / rm -f of the own symlink (removes the link, not the target) is not Allow"]
fn red_fp_rm_of_the_symlink_itself() {
    let e = env_prod("fplink", false);
    let x = &e.wt;
    expect_allow("fplink", &e, &[bash(x, "rm m"), bash(x, "rm -f m")]);
    intact(&e);
}

/// Controls on the same main: unlink/ln of the link and plain scratchpad file removal
/// are Allow.
#[test]
fn control_unlink_ln_and_scratchpad_file_rm_are_allow() {
    let e = env_prod("fpctl", false);
    let main = d(&e.main);
    expect_allow(
        "fpctl",
        &e,
        &[
            bash(&e.wt, "unlink m"),
            bash(&e.wt, &format!("ln -sfn {main} m")),
            bash(&e.sp, "rm -f build/o"),
        ],
    );
}
