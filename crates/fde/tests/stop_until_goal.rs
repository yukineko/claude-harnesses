// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! "Stop only at the goal" mechanism (user ruling 2026-12-15, verbatim:
//! 「mergeはどのセッションでもできる、ゴールまで止まらないというのは仕組みとしていれて。」
//! 「fdeの目的は目標を達成するまで止まらないこと…reload-pluginsの都合はどうしようもないとしても
//! 他が止まるのは理由がない限り認めない。どうしてもできる仕事がないなら、なぜできることを
//! すすめない?」).
//!
//! Incident: a session idled waiting on the session-master queue while the
//! backlog had claimable work. Today `fde stop-gate` blocks only sessions that
//! manually ran `backlog driver register`.
//!
//! AI judgment, post-review (reversible design decisions; NOT facts, NOT
//! measured against a spec -- the human reviews them via the D record):
//!
//! * D1 (REVERSED by the 2026-12-16 user ruling, verbatim:
//!   「無限loopは論外なので、そこはなおす」). The earlier D1 (2026-12-15) made the
//!   SessionStart hook register EVERY session of a repo with a backlog store
//!   as a backlog driver; the stop gate's P-driver check then blocked every
//!   stop of an ordinary session (one that never ran /fde:loop) while the
//!   backlog had pending items: an endless loop. New contract: there is NO
//!   automatic registration. Driver registration happens only on the explicit
//!   /fde:loop start (crates/fde/skills/loop/SKILL.md `backlog driver
//!   register`). Observable form, in a fixture repo that HAS a backlog store
//!   (`<repo>/.backlog/tasks.toml`), including when the store cannot be
//!   determined (`.backlog` is mode 000):
//!   (a) every fde command hooks.json declares under SessionStart (zero or
//!   more; none declared satisfies this vacuously) produces neither a
//!   `backlog driver register` call (PATH stub, calls.log) nor the registry
//!   file `<HOME>/.backlog/drivers/<fnv(project)>/<fnv(S)>.driver`;
//!   (b) running `session-start` directly (whether the subcommand still
//!   exists or was removed; a non-zero exit is acceptable if removed) also
//!   produces neither. The old `FDE_NO_AUTODRIVE` opt-out is no longer needed
//!   and is not tested.
//! * D2. The stop gate also blocks while this session OWNS a committed branch
//!   whose tip is not an ancestor of main. Ownership, as session creation
//!   works here (scripts/session-worktree-init.py): the session's worktree is
//!   `session-<id8>` (id8 = `session_id.split("-")[0][:8]`), registered in
//!   `<HOME>/.backlog/drivers/session-worktrees/<fnv1a64(session_id)>.driver`
//!   whose `project` field is the worktree path. The owned branch is the branch
//!   checked out in that worktree. If that cannot be read (worktree's `.git`
//!   broken; likewise an unreadable record or unresolvable main), ownership is
//!   undeterminable and, per CLAUDE.md section 3, resolves to BLOCK on the first
//!   stop (reason names `session-<id8>` and says 判定不能); the re-entry
//!   (stop_hook_active=true) is a bounded allow with a visible `systemMessage`
//!   -- never a silent pass. If the recorded worktree directory no longer
//!   exists the gate allows, but visibly (a `systemMessage` naming the branch).
//! * D3. Pending session-master queue items alone neither block nor allow:
//!   they are neither "work" that blocks a stop, nor a reason to let an
//!   otherwise-blocked stop through.
//!
//! DOES NOT PROVE: that /fde:loop's explicit `backlog driver register` still
//! works (SKILL.md text is not executed here); that no OTHER code path (a
//! different hook event, another plugin's SessionStart, a later subcommand)
//! registers a driver -- only the SessionStart commands declared in this
//! crate's hooks.json plus the literal `session-start` subcommand are run;
//! that the registration observers see every possible mechanism (only a
//! `backlog ... register ... <session>` line in the PATH stub and the one
//! registry file path are watched; a differently named/located record is not
//! seen); that the stop gate no longer loops for a session that DID run
//! /fde:loop (D2/D3 cover only branch ownership and the queue); behaviour
//! with several owned branches; the real `session-master` queue (D3 uses a
//! PATH stub that reports a pending item -- the real state format and group
//! key are not reproduced here); that the block clears after a real merge by
//! another session (only the ancestor relation is tested).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)).
//! No test here is `#[ignore]`d: all run by default with
//! `cargo test -p fde --test stop_until_goal`, and a RED test is observed by
//! running it before the implementation lands.

mod stage3_p4_support;

use serde_json::{json, Value};
use stage3_p4_support::*;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const SID: &str = "a1b2c3d4-0000-4000-8000-000000000001";
const OTHER_SID: &str = "e5f6a7b8-0000-4000-8000-000000000002";
const BRANCH: &str = "session-a1b2c3d4";
const OTHER_BRANCH: &str = "session-e5f6a7b8";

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

fn init_repo(f: &Fixture) {
    git(&f.project, &["init", "-b", "main"]);
    fs::write(f.project.join("a.txt"), "a\n").unwrap();
    git(&f.project, &["add", "a.txt"]);
    git(&f.project, &["commit", "-m", "init"]);
}

fn fnv_hex(s: &str) -> String {
    format!("{:016x}", harness_core::hash::fnv1a64(s.as_bytes()))
}

/// A `session-<id8>` worktree with one commit, registered for `sid` the way
/// scripts/session-worktree-init.py does. `merged`: fast-forward main onto it.
fn owned_branch(f: &Fixture, sid: &str, branch: &str, merged: bool) -> PathBuf {
    let wt_parent = f.root.join(".project-worktrees");
    fs::create_dir_all(&wt_parent).unwrap();
    let wt = wt_parent.join(branch);
    git(
        &f.project,
        &[
            "worktree",
            "add",
            "-b",
            branch,
            wt.to_str().unwrap(),
            "HEAD",
        ],
    );
    fs::write(wt.join("work.txt"), format!("work of {branch}\n")).unwrap();
    git(&wt, &["add", "work.txt"]);
    git(&wt, &["commit", "-m", "work"]);
    if merged {
        git(&f.project, &["merge", "--ff-only", branch]);
    }
    register_worktree(f, sid, &wt);
    wt
}

fn register_worktree(f: &Fixture, sid: &str, wt: &Path) {
    let dir = f.home.join(".backlog/drivers/session-worktrees");
    fs::create_dir_all(&dir).unwrap();
    let now = unix_now();
    let rec = json!({
        "session_id": sid,
        "pid": std::process::id(),
        "project": wt.to_string_lossy(),
        "registered_at": now,
        "heartbeat_at": now,
    });
    fs::write(
        dir.join(format!("{}.driver", fnv_hex(sid))),
        rec.to_string(),
    )
    .unwrap();
}

fn stop(f: &Fixture, wt: Option<&Path>) -> Outcome {
    let mut p = f.payload(false);
    if let Some(w) = wt {
        p["cwd"] = json!(w.to_string_lossy());
    }
    f.run_with_payload(&p)
}

/// `session-master` stub on PATH that reports one pending queue item to any
/// call (D3). Returns the PATH to use.
fn queue_pending_stub(f: &Fixture) -> String {
    let dir = f.root.join("path-stubs");
    let p = dir.join("session-master");
    fs::write(
        &p,
        "#!/bin/sh\necho '{\"pending\":1,\"queue\":[{\"id\":\"1\",\"kind\":\"merge\",\"status\":\"pending\"}]}'\nexit 0\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    format!("{}:/usr/bin:/bin", dir.display())
}

// ---------------------------------------------------------------- D2 / D3

#[test]
fn d2_stop_blocked_while_session_owns_unmerged_branch() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let wt = owned_branch(&f, SID, BRANCH, false);
    let o = stop(&f, Some(&wt));
    o.assert_exit0();
    assert!(
        o.blocked(),
        "this session owns {BRANCH}, committed and not merged into main: the stop must be blocked\n{}",
        o.dbg()
    );
    assert!(
        o.reason().contains(BRANCH),
        "the block reason names the unmerged branch {BRANCH}\n{}",
        o.dbg()
    );
}

/// Control: same setup, branch merged (tip is an ancestor of main).
#[test]
fn d2_control_stop_allowed_when_owned_branch_is_merged() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let wt = owned_branch(&f, SID, BRANCH, true);
    let o = stop(&f, Some(&wt));
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "the owned branch is merged into main: nothing left to block on\n{}",
        o.dbg()
    );
}

/// Control: an unmerged branch registered to ANOTHER session is not ours.
#[test]
fn d2_control_other_sessions_unmerged_branch_does_not_block() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let _wt = owned_branch(&f, OTHER_SID, OTHER_BRANCH, false);
    let o = stop(&f, None);
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "{OTHER_BRANCH} belongs to {OTHER_SID}, not to this session\n{}",
        o.dbg()
    );
}

/// SG-1 (CLAUDE.md section 3: undeterminable resolves to block, never allow).
/// First stop with undeterminable ownership BLOCKS (reason names the branch and
/// says 判定不能); the re-entry (stop_hook_active=true) is a bounded allow that
/// carries a visible systemMessage.
#[test]
fn d2_undeterminable_ownership_blocks_first_stop_then_bounded_allow() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let wt = owned_branch(&f, SID, BRANCH, false);
    // Break the worktree: its `.git` pointer now names a gitdir that is gone.
    fs::write(wt.join(".git"), "gitdir: /nonexistent/gitdir\n").unwrap();

    let mut first = f.payload(false);
    first["cwd"] = json!(wt.to_string_lossy());
    let o = f.run_with_payload(&first);
    o.assert_exit0();
    assert!(
        o.blocked(),
        "ownership undeterminable on the first stop must BLOCK (fail closed)\n{}",
        o.dbg()
    );
    let r = o.reason();
    assert!(
        r.contains(BRANCH) && r.contains("判定不能"),
        "block reason must name {BRANCH} and say 判定不能\n{}",
        o.dbg()
    );

    let mut again = f.payload(true);
    again["cwd"] = json!(wt.to_string_lossy());
    let o = f.run_with_payload(&again);
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "re-entry (stop_hook_active=true) must be a bounded allow\n{}",
        o.dbg()
    );
    let m = o.system_message();
    assert!(
        m.contains(BRANCH) || m.contains(wt.to_string_lossy().as_ref()),
        "the bounded allow must carry a systemMessage naming {BRANCH} or {} (never silent)\n{}",
        wt.display(),
        o.dbg()
    );
}

/// SG-3: the recorded worktree directory no longer exists. Still an allow, but
/// a visible one: a systemMessage naming the branch, never a silent pass.
#[test]
fn d2_removed_worktree_is_a_visible_allow_not_silent() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let wt = owned_branch(&f, SID, BRANCH, false);
    fs::remove_dir_all(&wt).unwrap();
    let o = f.run_with_payload(&f.payload(false));
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "a removed worktree is not an unmerged owned branch: must not block\n{}",
        o.dbg()
    );
    let m = o.system_message();
    assert!(
        m.contains(BRANCH),
        "removed worktree must be surfaced by a systemMessage naming {BRANCH}\n{}",
        o.dbg()
    );
}

/// D3 control: a pending session-master queue item with nothing else owned.
/// Today and after: not blocked (a queue item is not work to wait for).
#[test]
fn d3_control_pending_queue_alone_does_not_block() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let path = queue_pending_stub(&f);
    let o = f.run_payload(&path, &f.payload(false));
    o.assert_exit0();
    assert!(
        !o.blocked(),
        "a pending session-master queue item alone must not block the stop\n{}",
        o.dbg()
    );
}

/// D3: a pending queue item must not turn a D2 block into an allow.
#[test]
fn d3_pending_queue_does_not_lift_the_unmerged_branch_block() {
    let f = Fixture::for_session(SID);
    init_repo(&f);
    let wt = owned_branch(&f, SID, BRANCH, false);
    let path = queue_pending_stub(&f);
    let mut p = f.payload(false);
    p["cwd"] = json!(wt.to_string_lossy());
    let o = f.run_payload(&path, &p);
    o.assert_exit0();
    assert!(
        o.blocked(),
        "waiting on the session-master queue is not a reason to stop while {BRANCH} is unmerged\n{}",
        o.dbg()
    );
}

// --------------------------------------------------------------------- D1

/// The `fde` subcommand args of EVERY command hooks.json declares under
/// SessionStart. Empty when none is declared (D1 is then vacuously met for
/// the declared-command test).
fn declared_session_start_commands() -> Vec<Vec<String>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("hooks/hooks.json");
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut out = Vec::new();
    for e in v["hooks"]["SessionStart"].as_array().into_iter().flatten() {
        for h in e["hooks"].as_array().into_iter().flatten() {
            if let Some(c) = h["command"].as_str() {
                if let Some((_, rest)) = c.split_once("bin/fde") {
                    out.push(rest.split_whitespace().map(str::to_owned).collect());
                }
            }
        }
    }
    out
}

fn run_session_start(f: &Fixture, args: &[String]) -> Outcome {
    let path = format!("{}:/usr/bin:/bin", f.root.join("path-stubs").display());
    let payload = json!({
        "session_id": f.session,
        "cwd": f.project_str(),
        "hook_event_name": "SessionStart",
        "source": "startup",
        "transcript_path": f.transcript.to_string_lossy(),
    });
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_fde"));
    cmd.args(args)
        .current_dir(&f.project)
        .env("HOME", &f.home)
        .env("HARNESS_SANDBOX_HOME", &f.home)
        .env("XDG_STATE_HOME", f.home.join(".local/state"))
        .env("XDG_CONFIG_HOME", f.home.join(".config"))
        .env("XDG_DATA_HOME", f.home.join(".local/share"))
        .env("XDG_CACHE_HOME", f.home.join(".cache"))
        .env("CLAUDE_SESSION_ID", &f.session)
        .env("FDE_STATE_DIR", &f.state)
        .env("PATH", path)
        .env_remove("CLAUDE_PLUGIN_ROOT")
        .env_remove("BACKLOG_DISABLE")
        .env_remove("FDE_NO_AUTODRIVE")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn fde session-start");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().expect("wait fde session-start");
    Outcome {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn registered(f: &Fixture) -> bool {
    let via_cli = f
        .calls()
        .lines()
        .any(|l| l.contains("backlog") && l.contains("register") && l.contains(&f.session));
    via_cli || f.driver_path(&f.session).exists()
}

fn make_store(f: &Fixture) {
    init_repo(f);
    fs::create_dir_all(f.project.join(".backlog")).unwrap();
    fs::write(f.project.join(".backlog/tasks.toml"), "").unwrap();
}

/// Restores `.backlog` permissions so the tempdir can be cleaned up.
struct Restore(PathBuf);
impl Drop for Restore {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
    }
}

/// Runs each of `cmds` in a fixture repo with a backlog store (optionally
/// made undeterminable with mode 000) and asserts nothing registers a driver.
fn assert_no_registration(cmds: &[Vec<String>], undeterminable: bool, why: &str) {
    use std::os::unix::fs::PermissionsExt;
    for args in cmds {
        let f = Fixture::for_session(SID);
        make_store(&f);
        let dir = f.project.join(".backlog");
        let _restore = Restore(dir.clone());
        if undeterminable {
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
        }
        let o = run_session_start(&f, args);
        assert!(
            !registered(&f),
            "{why}: `fde {}` must not register a driver (ruling 2026-12-16: no auto-registration; \
             only an explicit /fde:loop does)\n{}\ncalls:\n{}",
            args.join(" "),
            o.dbg(),
            f.calls()
        );
    }
}

#[test]
fn d1_declared_session_start_commands_do_not_register_driver() {
    assert_no_registration(
        &declared_session_start_commands(),
        false,
        "backlog store present",
    );
}

#[test]
fn d1_declared_session_start_commands_do_not_register_when_store_undeterminable() {
    assert_no_registration(
        &declared_session_start_commands(),
        true,
        "backlog store undeterminable (mode 000)",
    );
}

#[test]
fn d1_direct_session_start_subcommand_does_not_register_driver() {
    let cmd = vec![vec!["session-start".to_owned()]];
    assert_no_registration(&cmd, false, "direct session-start, store present");
}

#[test]
fn d1_direct_session_start_subcommand_does_not_register_when_store_undeterminable() {
    let cmd = vec![vec!["session-start".to_owned()]];
    assert_no_registration(&cmd, true, "direct session-start, store undeterminable");
}
