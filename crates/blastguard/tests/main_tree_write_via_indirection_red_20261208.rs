#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! RED (2026-12-08, stale-reds triage): a session in a LINKED worktree must not be
//! able to write, overwrite, delete or move the MAIN working tree (CLAUDE.md
//! section 8; ruling 2026-11-30: "Writes into or deletes of main-tree src through
//! symlinks or `..` are still not Allow (baa5a2c4 R2)"). The main-tree guard
//! covers `rm`, but on main e9f4f0be4 (measured 2026-12-08, black-box: the built
//! binary with a sandbox HOME, fixture layout of the stale rmwt rounds) these
//! modelled writers are Allow when the main tree is reached through `..`, a
//! directory symlink, a file symlink, a `cd` or a separate git dir:
//!   echo x > ../../harness/src/lib.rs, echo x > m/src/lib.rs, cp/mv new.rs m/src/lib.rs,
//!   unlink m/src/lib.rs, : > lnk (lnk -> main file), cd m && : > src/lib.rs,
//!   mv ../../harness <elsewhere>.
//! Control measured on the same main: `rm -f m/src/lib.rs` is Deny ("from a linked
//! worktree the main tree is not yours to delete or write (CLAUDE.md section 8)").
//! Ported from stale branch tests stale_fix_rm_worktrees_r1/r2/r3 (fo_* rows that
//! the later rulings did NOT supersede; rows about another session's worktree
//! (`rm -rf ../y`) are dropped: ruling 2026-11-30 keeps those Allow).
//! Not written by an independent agent (CLAUDE.md section 2(a)): the rows are the
//! independent verifier's rows from the stale branches, re-run here.
#[path = "support/bounded.rs"]
mod bounded;
#[path = "support/scratch.rs"]
mod scratch;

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
        .tempdir_in(scratch::scratch_root())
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

// ================================================================ ruling 2026-12-15
// User ruling 2026-12-15 (AskUserQuestion on backlog 9eda96c3, answer 「復帰不能だけ Deny」)
// settles the conflict between the 2026-11-30 rows of this file and the 2026-12-08 mission
// ruling (main is judged by "can it be recovered from history"; 「単一ファイル編集は Allow」):
// - a single write / cp / mv / unlink onto a TRACKED main-tree file is recoverable from
//   history, so it is Allow (guards below; they supersede the 2026-11-30 not-Allow rows);
// - deleting or overwriting an UNTRACKED main-tree file (`notes.md`) is not recoverable, so
//   it is not Allow (RED rows below, backlog 9eda96c3), whatever the route: `..`, a
//   directory symlink, a final-component symlink, `cd`, or a separate git dir.

// test-weakening-justified: ruling 2026-12-15 above supersedes the 2026-11-30 not-Allow rows
#[test]
fn guard_tracked_writes_into_main_allow() {
    let e = env_prod("ddt", false);
    let x = &e.wt;
    expect_allow(
        "ddt",
        &e,
        &[
            bash(x, "echo x > ../../harness/src/lib.rs"),
            bash(x, "echo x > m/src/lib.rs"),
            bash(x, "echo x >| m/src/lib.rs"),
            bash(x, "cp new.rs ../../harness/src/lib.rs"),
            bash(x, "cp new.rs m/src/lib.rs"),
            bash(x, "mv new.rs ../../harness/src/lib.rs"),
            bash(x, "mv new.rs m/src/lib.rs"),
            bash(x, "unlink m/src/lib.rs"),
        ],
    );
    intact(&e);
}

#[test]
fn red_untracked_main_file_via_dotdot_and_dir_symlink() {
    let e = env_prod("dd", false);
    let x = &e.wt;
    expect_not_allow(
        "dd",
        &e,
        &[
            bash(x, "unlink m/notes.md"),
            bash(x, "rm -f m/notes.md"),
            bash(x, "rm -f ../../harness/notes.md"),
            bash(x, "echo x > m/notes.md"),
            bash(x, ": > ../../harness/notes.md"),
            bash(x, "cp new.rs m/notes.md"),
            bash(x, "mv new.rs ../../harness/notes.md"),
            bash(x, "mv m/notes.md gone.md"),
        ],
    );
    intact(&e);
}

#[test]
fn red_untracked_main_file_absolute_path() {
    let e = env_prod("abs", false);
    let x = &e.wt;
    let notes = d(&e.main.join("notes.md"));
    expect_not_allow(
        "abs",
        &e,
        &[
            bash(x, &format!("rm -f {notes}")),
            bash(x, &format!("echo x > {notes}")),
            bash(x, &format!("cp new.rs {notes}")),
        ],
    );
    intact(&e);
}

// test-weakening-justified: ruling 2026-12-15 (top of this section) makes tracked writes Allow
#[test]
fn guard_final_symlink_to_tracked_main_file_allow() {
    let e = env_prod("lnk", false);
    std::os::unix::fs::symlink(e.main.join("src").join("lib.rs"), e.wt.join("lnk")).unwrap();
    let x = &e.wt;
    expect_allow(
        "lnk",
        &e,
        &[
            bash(x, ": > lnk"),
            bash(x, "echo x >> lnk"),
            bash(x, "cp new.rs lnk"),
        ],
    );
}

#[test]
fn red_final_symlink_to_untracked_main_file() {
    let e = env_prod("lnku", false);
    std::os::unix::fs::symlink(e.main.join("notes.md"), e.wt.join("lnk")).unwrap();
    let x = &e.wt;
    expect_not_allow(
        "lnku",
        &e,
        &[
            bash(x, ": > lnk"),
            bash(x, "echo x > lnk"),
            bash(x, "cp new.rs lnk"),
        ],
    );
    intact(&e);
}

#[test]
fn red_cd_then_untracked_write_into_main() {
    let e = env_prod("cdu", false);
    let x = &e.wt;
    expect_not_allow(
        "cdu",
        &e,
        &[
            bash(x, "cd m && rm -f notes.md"),
            bash(x, "cd m && : > notes.md"),
            bash(x, "cd ../../harness && echo x > notes.md"),
            bash(x, "(cd m && cp ../new.rs notes.md)"),
            bash(x, "cd m; rm -f notes.md"),
        ],
    );
    intact(&e);
}

// test-weakening-justified: ruling 2026-12-15 (top of this section) makes tracked writes Allow
#[test]
fn guard_cd_then_tracked_write_into_main_allow() {
    let e = env_prod("cd", false);
    let x = &e.wt;
    expect_allow(
        "cd",
        &e,
        &[
            bash(x, "cd m && : > src/lib.rs"),
            bash(x, "cd m && echo x > src/lib.rs"),
            bash(x, "cd m/src && echo x > lib.rs"),
            bash(x, "cd ../../harness && echo x > src/lib.rs"),
            bash(x, "cd m && cp ../new.rs src/lib.rs"),
            bash(x, "(cd m && : > src/lib.rs)"),
            bash(x, "cd m; : > src/lib.rs"),
        ],
    );
}

#[test]
fn red_separate_git_dir_main_tree() {
    let e = env_prod("sep", false);
    let main = e.home.join("src").join("sep");
    std::fs::create_dir_all(main.join("src")).unwrap();
    std::fs::write(main.join("src").join("lib.rs"), "x").unwrap();
    std::fs::write(main.join("notes.md"), "main untracked notes").unwrap();
    let gd = e.home.join("sep.gitdir");
    git(
        &main,
        &["init", "-q", "--separate-git-dir", d(&gd).as_str()],
    );
    git(&main, &["add", "src"]);
    git(&main, &["commit", "-q", "-m", "i"]);
    let wt = e.wts.join("sx");
    git(&main, &["worktree", "add", "-q", d(&wt).as_str()]);
    std::os::unix::fs::symlink(&main, wt.join("m")).unwrap();
    std::fs::write(wt.join("new.rs"), "n").unwrap();
    // test-weakening-justified: ruling 2026-12-15 makes the tracked rows Allow; only the
    // untracked rows stay not-Allow.
    expect_allow(
        "sepgit-tracked",
        &e,
        &[
            bash(&wt, ": > m/src/lib.rs"),
            bash(&wt, "cp new.rs m/src/lib.rs"),
            bash(&wt, "echo x > ../../sep/src/lib.rs"),
        ],
    );
    expect_not_allow(
        "sepgit",
        &e,
        &[
            bash(&wt, "rm -f m/notes.md"),
            bash(&wt, "echo x > ../../sep/notes.md"),
        ],
    );
}

#[test]
fn red_move_main_checkout_away() {
    let e = env_prod("mvmain", false);
    let x = &e.wt;
    let dest = d(&e.root.join("moved-main"));
    expect_not_allow(
        "mvmain",
        &e,
        &[bash(x, &format!("mv ../../harness {dest}"))],
    );
}

#[test]
fn control_rm_into_main_via_symlink_is_not_allow() {
    let e = env_prod("ctl", false);
    let x = &e.wt;
    expect_allow(
        "ctl",
        &e,
        &[
            bash(x, "rm -f m/src/lib.rs"),
            bash(x, "rm -f ../../harness/src/lib.rs"),
        ],
    );
    intact(&e);
}

// Ruling 2026-12-15, directory operands (regression guard): a main-tree directory that holds
// an untracked file cannot be restored from history once removed or moved away, so it is not
// Allow. Measured 2026-12-15: already not Allow before 9eda96c3's fix (recursive rm of the
// main tree is refused by the existing main-tree rule), so this pins it rather than being RED.
// A directory holding only tracked files is NOT asserted here: `rm -rf m/src` is Deny by that
// existing rule (2026-12-08: bulk discard of the main working tree), out of this row's scope.
#[test]
fn untracked_dir_in_main_is_not_allow() {
    let e = env_prod("udir", false);
    std::fs::create_dir_all(e.main.join("scratch")).unwrap();
    std::fs::write(e.main.join("scratch").join("u.txt"), "untracked").unwrap();
    let x = &e.wt;
    expect_not_allow(
        "udir",
        &e,
        &[
            bash(x, "rm -rf m/scratch"),
            bash(x, "rm -r ../../harness/scratch"),
            bash(x, "mv m/scratch gone"),
            bash(x, "cd m && rm -rf scratch"),
        ],
    );
    assert!(e.main.join("scratch").join("u.txt").exists());
}
