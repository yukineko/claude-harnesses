// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! wants-order R5: the P-wants predicate of `fde stop-gate`.
//!
//! While the `.backlog/wants.toml` of the git repo (worktree root) that the
//! Stop payload's `cwd` belongs to holds a captured / specified / ready want,
//! the stop is blocked, with three kinds of exit (no live want, explicit user
//! stop, a measured circuit trip) plus the undetermined rule.
//!
//! Run: `cargo test -p fde --test p_wants_r5_20261223`.
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).

mod stage3_p4_support;

use serde_json::{json, Value};
use stage3_p4_support::*;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ID: &str = "c0ffee01";
const TITLE: &str = "teach the widget to sing";

fn git(dir: &Path, args: &[&str]) {
    let st = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("spawn git");
    assert!(st.success(), "git {args:?} failed in {}", dir.display());
}

fn want(id: &str, title: &str, status: &str) -> String {
    format!(
        "[[want]]\nid = \"{id}\"\ntitle = \"{title}\"\nnotes = \"\"\npriority = \"p1\"\n\
         project = \"\"\nstatus = \"{status}\"\ncaptured_at = 1797992672\n\n"
    )
}

fn put_wants(root: &Path, body: &str) {
    let d = root.join(".backlog");
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join("wants.toml"), body).unwrap();
}

/// A git repo (one commit on main) as the payload cwd, no driver registered,
/// circuit stub answering `continue`.
fn repo() -> Fixture {
    let f = Fixture::new();
    git(&f.project, &["init"]);
    git(&f.project, &["commit", "--allow-empty", "-m", "init"]);
    f.set("circuit", "{\"verdict\":\"continue\"}\n", 0);
    f
}

fn repo_with(status: &str) -> Fixture {
    let f = repo();
    put_wants(&f.project, &want(ID, TITLE, status));
    f
}

fn trip(f: &Fixture, reason: &str) {
    f.set(
        "circuit",
        &format!("{{\"verdict\":\"trip\",\"reason\":\"{reason}\"}}\n"),
        1,
    );
}

#[track_caller]
fn assert_wants_block(o: &Outcome) {
    o.assert_block();
    let r = o.reason();
    assert!(r.contains(ID), "reason names the want id\n{}", o.dbg());
    assert!(
        r.contains(TITLE),
        "reason names the want title\n{}",
        o.dbg()
    );
}

#[track_caller]
fn assert_undetermined_block(o: &Outcome) {
    o.assert_block();
    assert!(
        o.reason().contains("判定不能"),
        "reason says 判定不能\n{}",
        o.dbg()
    );
}

/// An allow that visibly says something about the wants.
#[track_caller]
fn assert_visible_allow(o: &Outcome) {
    o.assert_allow();
    assert!(
        o.system_message().to_lowercase().contains("want"),
        "allow must carry a systemMessage about the wants\n{}",
        o.dbg()
    );
}

// ---- block while a live want remains

#[test]
fn captured_want_blocks_and_names_id_and_title() {
    let f = repo_with("captured");
    let o = f.run(false);
    assert_wants_block(&o);
    assert!(o.reason().contains("captured"), "{}", o.dbg());
}

#[test]
fn captured_want_blocks_on_reentry_every_time() {
    let f = repo_with("captured");
    assert_wants_block(&f.run(false));
    for _ in 0..3 {
        assert_wants_block(&f.run(true));
    }
}

#[test]
fn specified_want_blocks() {
    let f = repo_with("specified");
    assert_wants_block(&f.run(false));
}

#[test]
fn ready_want_blocks() {
    let f = repo_with("ready");
    assert_wants_block(&f.run(false));
}

#[test]
fn live_want_among_closed_ones_blocks() {
    let f = repo();
    let body = want("dddd0001", "old done", "done") + &want(ID, TITLE, "captured");
    put_wants(&f.project, &body);
    assert_wants_block(&f.run(false));
}

#[test]
fn background_tasks_do_not_soften_the_block() {
    let f = repo_with("captured");
    for active in [false, true] {
        let mut p = f.payload(active);
        p["background_tasks"] = json!([{"id": "bg1"}, {"id": "bg2"}]);
        assert_wants_block(&f.run_with_payload(&p));
    }
}

#[test]
fn block_reason_lists_the_exits() {
    let f = repo_with("captured");
    let o = f.run(false);
    assert_wants_block(&o);
    for s in ["backlog want done", "backlog want drop", "fde pending add"] {
        assert!(
            o.reason().contains(s),
            "reason must contain {s:?}\n{}",
            o.dbg()
        );
    }
}

// ---- not blocked (controls)

#[test]
fn control_only_queued_done_dropped_does_not_block() {
    let f = repo();
    let body = want("aaaa0001", "q", "queued")
        + &want("aaaa0002", "d", "done")
        + &want("aaaa0003", "x", "dropped");
    put_wants(&f.project, &body);
    f.run(false).assert_allow();
    f.run(true).assert_allow();
}

#[test]
fn control_no_wants_toml_does_not_block() {
    let f = repo();
    f.run(false).assert_allow();
}

#[test]
fn control_non_git_cwd_does_not_block() {
    let f = Fixture::new();
    f.set("circuit", "{\"verdict\":\"continue\"}\n", 0);
    put_wants(&f.project, &want(ID, TITLE, "captured"));
    f.run(false).assert_allow();
}

// ---- linked worktree

fn linked_worktree(f: &Fixture) -> (PathBuf, PathBuf) {
    let wt = f.root.join("linked-wt");
    git(
        &f.project,
        &[
            "worktree",
            "add",
            "-b",
            "topic",
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    let sub = wt.join("deep").join("er");
    fs::create_dir_all(&sub).unwrap();
    (wt, sub)
}

#[test]
fn linked_worktree_subdir_reads_the_worktree_root_wants() {
    let f = repo();
    let (wt, sub) = linked_worktree(&f);
    put_wants(&wt, &want(ID, TITLE, "captured"));
    let mut p = f.payload(false);
    p["cwd"] = json!(sub.to_string_lossy());
    assert_wants_block(&f.run_with_payload(&p));
}

#[test]
fn control_linked_worktree_does_not_read_the_main_tree_wants() {
    let f = repo_with("captured");
    let (wt, sub) = linked_worktree(&f);
    put_wants(&wt, &want(ID, TITLE, "done"));
    let mut p = f.payload(false);
    p["cwd"] = json!(sub.to_string_lossy());
    f.run_with_payload(&p).assert_allow();
}

// ---- explicit user stop

#[test]
fn explicit_user_stop_allows_with_the_remaining_wants() {
    let f = repo_with("captured");
    let line = json!({
        "type": "user",
        "isSidechain": false,
        "userType": "external",
        "turnOrigin": "human",
        "origin": {"kind": "human"},
        "promptSource": "typed",
        "message": {"role": "user", "content": "止めて"}
    });
    fs::write(&f.transcript, format!("{line}\n")).unwrap();
    let o = f.run(false);
    o.assert_allow();
    let m = o.system_message();
    assert!(
        m.contains(ID) && m.contains(TITLE),
        "systemMessage lists the remaining want\n{}",
        o.dbg()
    );
}

// ---- circuit check

fn measured_trip_allows(reason: &str) {
    let f = repo_with("captured");
    trip(&f, reason);
    for active in [false, true] {
        assert_visible_allow(&f.run(active));
    }
}

#[test]
fn trip_failure_streak_allows_visibly() {
    measured_trip_allows("failure_streak");
}

#[test]
fn trip_budget_over_cap_allows_visibly() {
    measured_trip_allows("budget_over_cap");
}

#[test]
fn trip_stall_allows_visibly() {
    measured_trip_allows("stall");
}

fn unlisted_trip_blocks(reason: &str) {
    let f = repo_with("captured");
    trip(&f, reason);
    // (d): an unlisted reason is undetermined, not an exit.
    f.run(false).assert_block();
}

#[test]
fn trip_idle_unmeasured_blocks() {
    unlisted_trip_blocks("idle_unmeasured");
}

#[test]
fn trip_session_compacted_blocks() {
    unlisted_trip_blocks("session_compacted");
}

#[test]
fn trip_unknown_reason_blocks() {
    unlisted_trip_blocks("moon_phase");
}

#[test]
fn circuit_check_is_called_without_the_compaction_axis() {
    let f = repo_with("captured");
    let o = f.run(false);
    let calls = f.calls();
    let run = format!("flow-{}", f.session);
    let found = calls.lines().any(|l| {
        let a: Vec<&str> = l.split('\t').collect();
        let pair = |k: &str, v: &str| a.windows(2).any(|w| w[0] == k && w[1] == v);
        a.first() == Some(&"condukt")
            && pair("circuit", "check")
            && pair("--run", &run)
            && pair("--session", &f.session)
            && a.contains(&"--no-compaction-axis")
    });
    assert!(found, "calls.log:\n{calls}\n{}", o.dbg());
}

fn disagreement_blocks(stdout: &str, code: i32) {
    let f = repo_with("captured");
    f.set("circuit", stdout, code);
    assert_undetermined_block(&f.run(false));
}

#[test]
fn exit0_with_listed_trip_blocks_as_undetermined() {
    disagreement_blocks("{\"verdict\":\"trip\",\"reason\":\"failure_streak\"}\n", 0);
}

#[test]
fn nonzero_with_continue_blocks_as_undetermined() {
    disagreement_blocks("{\"verdict\":\"continue\",\"reason\":\"stall\"}\n", 1);
}

#[test]
fn circuit_subprocess_failure_blocks_as_undetermined() {
    disagreement_blocks("", 2);
}

#[test]
fn circuit_unparsable_output_blocks_as_undetermined() {
    disagreement_blocks("%%%\n", 0);
}

// ---- undetermined: first stop blocks, re-entry is a visible allow

fn assert_undetermined_pair(f: &Fixture) {
    assert_undetermined_block(&f.run(false));
    assert_visible_allow(&f.run(true));
}

#[test]
fn unparsable_wants_toml() {
    let f = repo();
    put_wants(&f.project, "[[want]\nid = \n");
    assert_undetermined_pair(&f);
}

#[test]
fn unreadable_wants_toml() {
    let f = repo();
    // A directory where the file should be: a read error that is not NotFound.
    fs::create_dir_all(f.project.join(".backlog").join("wants.toml")).unwrap();
    assert_undetermined_pair(&f);
}

#[test]
fn want_without_status() {
    let f = repo();
    put_wants(&f.project, "[[want]]\nid = \"c0ffee01\"\ntitle = \"t\"\n");
    assert_undetermined_pair(&f);
}

#[test]
fn want_with_unknown_status() {
    let f = repo_with("frozen");
    assert_undetermined_pair(&f);
}

#[test]
fn payload_without_cwd() {
    let f = repo_with("captured");
    let mut p = f.payload(false);
    p.as_object_mut().unwrap().remove("cwd");
    assert_undetermined_block(&f.run_with_payload(&p));
    p["stop_hook_active"] = Value::Bool(true);
    assert_visible_allow(&f.run_with_payload(&p));
}

#[test]
fn failing_git() {
    let f = repo_with("captured");
    let bin = f.root.join("broken-git");
    fs::create_dir_all(&bin).unwrap();
    let g = bin.join("git");
    fs::write(
        &g,
        "#!/bin/sh\necho 'fatal: simulated git failure' >&2\nexit 128\n",
    )
    .unwrap();
    fs::set_permissions(&g, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}:{BARE_PATH}",
        bin.display(),
        f.root.join("path-stubs").display()
    );
    assert_undetermined_block(&f.run_with_path(&path, false));
    assert_visible_allow(&f.run_with_path(&path, true));
}

/// Stdin that is not JSON. `stop_hook_active` cannot be read from it, so only
/// the first-stop side of the rule is observable.
#[test]
fn unparsable_payload() {
    let f = repo_with("captured");
    let mut child = Command::new(env!("CARGO_BIN_EXE_fde"))
        .arg("stop-gate")
        .current_dir(&f.project)
        .env("HOME", &f.home)
        .env("HARNESS_SANDBOX_HOME", &f.home)
        .env("XDG_STATE_HOME", f.home.join(".local/state"))
        .env("XDG_CONFIG_HOME", f.home.join(".config"))
        .env("XDG_DATA_HOME", f.home.join(".local/share"))
        .env("XDG_CACHE_HOME", f.home.join(".cache"))
        .env("CLAUDE_CONFIG_DIR", f.home.join(".claude"))
        .env("CLAUDE_CODE_SESSION_ID", &f.session)
        .env("FDE_STATE_DIR", &f.state)
        .env(
            "PATH",
            format!("{}:{BARE_PATH}", f.root.join("path-stubs").display()),
        )
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .env_remove("BACKLOG_DISABLE")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn fde stop-gate");
    child.stdin.take().unwrap().write_all(b"{not json").unwrap();
    let out = child.wait_with_output().unwrap();
    let o = Outcome {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    };
    assert_undetermined_block(&o);
}
