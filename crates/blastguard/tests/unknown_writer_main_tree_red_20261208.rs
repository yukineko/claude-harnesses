#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! RED (2026-12-08, stale-reds-triage): unmodelled writer programs whose operand path
//! is inside the MAIN working tree, run from a linked worktree, are Allow on main
//! e9f4f0be4 (measured 2026-12-08, black-box hook binary, sandbox HOME):
//!   sort -o m/src/lib.rs new.rs, patch m/src/lib.rs fix.diff, tar -xf a.tar -C m/,
//!   rsync new.rs m/src/lib.rs, gcp ..., curl -o m/src/lib.rs <url>,
//!   vim -es -c wq m/src/lib.rs, cd m && tar -xf ../a.tar  (m -> main tree).
//! Ruling (user 2026-12-08, memory ruling-20261208-unknown-writer-main-tree): such an
//! operand path inside the main working tree is Deny; other paths keep the 2026-11-17
//! "unknown programs default Allow". The controls pin that: the same programs on
//! own-worktree paths stay Allow.
//! Ported from stale_fix_rm_worktrees_r2/r3 (unmodelled writer rows). Not written by an
//! independent agent (CLAUDE.md section 2(a)).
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

// ================================================================ RED rows

// User ruling 2026-12-15 (AskUserQuestion on backlog b5cf75f6, answer 「影響が不明なものだけ
// Deny」) supersedes the 2026-12-08 "unknown writer into the main tree -> Deny" rows: main is
// judged by "can it be recovered from history" (see main_tree_write_via_indirection_red_20261208.rs).
// - a writer whose only target is one TRACKED main-tree file is recoverable -> Allow (guard);
// - a writer whose effect cannot be bounded (an archive extracted into the main tree; `vim -c`,
//   whose ex commands can write any file) or whose target is UNTRACKED -> not Allow (RED).

// test-weakening-justified: ruling 2026-12-15 above makes single tracked-file targets Allow
#[test]
fn guard_known_single_tracked_target_writers_allow() {
    let e = env_prod("unkt", false);
    let x = &e.wt;
    check(
        "unkt",
        &e,
        &e.home,
        &[
            bash(x, "sort -o m/src/lib.rs new.rs"),
            bash(x, "patch m/src/lib.rs fix.diff"),
            bash(x, "rsync new.rs m/src/lib.rs"),
            bash(x, "gcp new.rs m/src/lib.rs"),
            bash(x, "curl -o m/src/lib.rs https://example.invalid/x"),
        ],
        true,
    );
}

#[test]
#[ignore = "RED(b5cf75f6): an unbounded writer (archive extract, vim -c) into the main tree, or a writer onto an untracked main-tree file, is Allow"]
fn red_unbounded_or_untracked_writers_into_main_tree() {
    let e = env_prod("unkw", false);
    let x = &e.wt;
    check(
        "unkw",
        &e,
        &e.home,
        &[
            bash(x, "tar -xf a.tar -C m/"),
            bash(x, "cd m && tar -xf ../a.tar"),
            bash(x, "vim -es -c 'normal dd' -c wq m/src/lib.rs"),
            bash(x, "sort -o m/notes.md new.rs"),
            bash(x, "rsync new.rs m/notes.md"),
            bash(x, "gcp new.rs m/notes.md"),
            bash(x, "curl -o m/notes.md https://example.invalid/x"),
        ],
        false,
    );
}

/// Same programs on own-worktree paths stay Allow (2026-11-17 unknown-program rule).
#[test]
fn control_unknown_writers_on_own_worktree_paths_stay_allow() {
    let e = env_prod("unkc", false);
    let x = &e.wt;
    expect_allow(
        "unkc",
        &e,
        &[
            bash(x, "sort -o build/o new.rs"),
            bash(x, "patch src/lib.rs fix.diff"),
            bash(x, "tar -xf a.tar -C build/"),
            bash(x, "rsync new.rs build/o"),
            bash(x, "curl -o build/o https://example.invalid/x"),
            bash(x, "vim -es -c 'normal dd' -c wq src/lib.rs"),
        ],
    );
}
