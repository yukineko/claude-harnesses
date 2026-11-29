// このファイルは丸ごと integration test なので unwrap/expect/panic を許可する
// (workspace の [workspace.lints.clippy] は production 向けの deny)。
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED reproduction: the session worked in a LINKED git worktree while the
//! Stop-hook `cwd` was the primary tree (observed 2026-10-22 00:00:07: donegate
//! logged `{"attempt":0,"checks":[],"verdict":"green"}` although the worktree
//! held uncommitted session edits). donegate uses `input.cwd_or_current()` as
//! its only root, so it judged a tree the session never touched.
//!
//! Intended contract: roots = hook cwd ∪ git toplevel of every file the
//! session transcript records as written; the gate runs per root. If the
//! session wrote files but the check set is empty, or a written root cannot be
//! resolved (path gone / not a git repo), the stop BLOCKS with a reason naming
//! the roots. A session with no recorded writes still allows.
//!
//! SUPERSEDED by user rulings 2026-11-08, verbatim: "donegateのworktreeテストは
//! 問題ありすぎるので即時に停止" and "donegateそのものが他のworktreeを見たり検証
//! したりテストしたりすることは禁止とする". donegate judges ONLY the hook cwd. It
//! no longer resolves the roots of writes outside the cwd: a linked worktree
//! (or any other path) the session wrote into is not run, not blocked on, and
//! not named. The tests that pinned the old per-root contract are re-scoped to
//! that; each says what it used to assert. Re-scoped by the implementer of the
//! ruling (not a disinterested author).
//!
//! Fixture: `$HOME` is a tempdir; its `.harness/trust.toml` lists BOTH the
//! primary tree and the linked worktree (canonical paths); `HARNESS_TRUST_ALL`
//! is removed. So an allow cannot come from an untrusted-root degrade.
//! `control_cwd_is_the_worktree_runs_its_check` proves the worktree's check
//! really runs when it IS the cwd (anti-vacuity for the RED test).
//!
//! Written by a disinterested author (CLAUDE.md section 2(a)).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

static N: AtomicU32 = AtomicU32::new(0);

const MARKER: &str = "ran.marker";

struct Fixture {
    home: PathBuf,
    primary: PathBuf,
    wt: PathBuf,
}

fn git(dir: &Path, args: &[&str]) {
    let st = harness_core::git_env::scrub(&mut Command::new("git"))
        .current_dir(dir)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("git runs");
    assert!(st.success(), "git {args:?} failed in {}", dir.display());
}

impl Fixture {
    /// `primary_toml` is committed in the primary tree; `wt_toml` overwrites
    /// `donegate.toml` (uncommitted) in the linked worktree.
    fn new(primary_toml: &str, wt_toml: &str) -> Fixture {
        let n = N.fetch_add(1, Ordering::SeqCst);
        let home = std::env::temp_dir().join(format!("dg-wtroots-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let primary = home.join("primary");
        std::fs::create_dir_all(&primary).unwrap();
        git(&primary, &["init", "-q"]);
        git(&primary, &["config", "user.email", "t@t.com"]);
        git(&primary, &["config", "user.name", "t"]);
        std::fs::write(primary.join("seed.rs"), "fn seed() {}\n").unwrap();
        std::fs::write(primary.join("donegate.toml"), primary_toml).unwrap();
        git(&primary, &["add", "seed.rs", "donegate.toml"]);
        git(
            &primary,
            &["-c", "commit.gpgsign=false", "commit", "-qm", "init"],
        );
        let wt = home.join("linked-wt");
        git(
            &primary,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "wt-branch",
                wt.to_str().unwrap(),
            ],
        );
        // The session's uncommitted edits live in the linked worktree only.
        std::fs::write(wt.join("donegate.toml"), wt_toml).unwrap();
        std::fs::write(wt.join("session_edit.rs"), "fn edited() {}\n").unwrap();

        let primary = primary.canonicalize().unwrap();
        let wt = wt.canonicalize().unwrap();
        std::fs::create_dir_all(home.join(".harness")).unwrap();
        std::fs::write(
            home.join(".harness/trust.toml"),
            format!(
                "trusted = [\"{}\", \"{}\"]\n",
                primary.display(),
                wt.display()
            ),
        )
        .unwrap();
        Fixture { home, primary, wt }
    }

    fn transcript(&self, uses: &[(&str, serde_json::Value)]) -> PathBuf {
        let d = self.home.join(".claude/projects/-slug");
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("sess.jsonl");
        let mut body = String::from(r#"{"type":"user","message":{"role":"user","content":"go"}}"#);
        body.push('\n');
        for (tool, input) in uses {
            body.push_str(
                &serde_json::json!({
                    "parentUuid": "p", "isSidechain": false,
                    "message": {"model": "claude-opus-5", "id": "m1", "type": "message",
                        "role": "assistant",
                        "content": [{"type": "tool_use", "id": "t1", "name": tool, "input": input}]}
                })
                .to_string(),
            );
            body.push('\n');
        }
        std::fs::write(&p, body).unwrap();
        p
    }

    /// Run `donegate gate` with hook `cwd` = `cwd`. Returns (decision, reason, stdout, stderr).
    fn stop(&self, cwd: &Path, transcript: &Path) -> (String, String, String, String) {
        let payload = serde_json::json!({
            "session_id": "s-wtroots",
            "transcript_path": transcript.to_string_lossy(),
            "cwd": cwd.to_string_lossy(),
            "hook_event_name": "Stop",
            "stop_hook_active": false,
        })
        .to_string();
        let mut child =
            harness_core::git_env::scrub(&mut Command::new(env!("CARGO_BIN_EXE_donegate")))
                .arg("gate")
                .current_dir(cwd)
                .env("HOME", &self.home)
                .env("CLAUDE_CODE_SESSION_ID", "s-wtroots")
                .env_remove("DONEGATE_DISABLE")
                .env_remove("HARNESS_TRUST_ALL")
                .env_remove("HARNESS_WORKTREE_ORIGIN_DIR")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("donegate spawns");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.code(), Some(0), "Stop hook must exit 0");
        let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
        let v = serde_json::from_str::<serde_json::Value>(stdout.trim()).ok();
        let g = |k: &str| {
            v.as_ref()
                .and_then(|v| v.get(k))
                .and_then(|d| d.as_str())
                .unwrap_or("")
                .to_string()
        };
        (
            g("decision"),
            g("reason"),
            stdout,
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

/// Creates `dir` with mode 000 on construction and restores 0o755 on drop, so
/// teardown can delete it even when an assert panics. Only call it after the
/// transcript (which lives under the same home) is written.
struct LockedDir(PathBuf);

impl LockedDir {
    fn new(dir: &Path) -> LockedDir {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o000)).unwrap();
        LockedDir(dir.to_path_buf())
    }
}

impl Drop for LockedDir {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
    }
}

fn edit(path: &Path) -> (&'static str, serde_json::Value) {
    (
        "Edit",
        serde_json::json!({"file_path": path.to_string_lossy(), "old_string": "a", "new_string": "b"}),
    )
}

fn read(path: &Path) -> (&'static str, serde_json::Value) {
    (
        "Read",
        serde_json::json!({"file_path": path.to_string_lossy()}),
    )
}

fn exit0_toml() -> String {
    "max_attempts = 50\n\n[[check]]\nname = \"primary-ok\"\ncmd = \"exit 0\"\n".to_string()
}

fn marker_fail_toml() -> String {
    format!(
        "max_attempts = 50\n\n[[check]]\nname = \"wt-check\"\ncmd = \"echo ran > {MARKER}; exit 1\"\n"
    )
}

/// ANTI-VACUITY CONTROL: with the worktree itself as cwd, its declared check
/// runs (marker written) and blocks. Proves the worktree is trusted and its
/// config honored, so the RED test below cannot be a trust-degrade allow.
#[test]
fn control_cwd_is_the_worktree_runs_its_check() {
    let f = Fixture::new(&exit0_toml(), &marker_fail_toml());
    let tp = f.transcript(&[edit(&f.wt.join("session_edit.rs"))]);
    let (decision, reason, out, err) = f.stop(&f.wt, &tp);
    assert!(
        f.wt.join(MARKER).exists(),
        "apparatus: the worktree check must run when cwd is the worktree; out={out:?} err={err:?}"
    );
    assert_eq!(decision, "block", "reason={reason:?} err={err:?}");
}

/// No output stream of a stop may name `wt` (donegate does not report on
/// another worktree; user rulings 2026-11-08).
fn assert_not_named(wt: &Path, out: &str, err: &str) {
    let w = wt.display().to_string();
    assert!(
        !out.contains(&w) && !err.contains(&w),
        "donegate must not report on another worktree ({w}); out={out:?} err={err:?}"
    );
}

/// Re-scoped by user rulings 2026-11-08 (module docs). Was
/// `worktree_check_runs_when_cwd_is_the_primary_tree`: the worktree's check
/// ran and blocked. Now: hook cwd = primary tree, the session's Edit names a
/// file in the linked worktree — the worktree's RED check does not run, does
/// not block and is not named; the primary tree's own check still runs.
#[test]
fn worktree_check_not_run_when_cwd_is_the_primary_tree() {
    let primary_marker = "max_attempts = 50\n\n[[check]]\nname = \"primary-ok\"\n\
                          cmd = \"echo ran > primary-ran.txt; exit 0\"\n";
    let f = Fixture::new(primary_marker, &marker_fail_toml());
    let tp = f.transcript(&[
        edit(&f.wt.join("session_edit.rs")),
        edit(&f.primary.join("seed.rs")),
    ]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert!(
        !f.wt.join(MARKER).exists(),
        "the linked worktree's check must not run. decision={decision:?} out={out:?} err={err:?}"
    );
    assert_ne!(
        decision, "block",
        "another worktree must not block; reason={reason:?}"
    );
    assert_not_named(&f.wt, &out, &err);
    assert!(
        f.primary.join("primary-ran.txt").exists(),
        "the primary tree's own check must still run; err={err:?}"
    );
}

/// The other direction (added for the 2026-11-08 rulings): a RED check in the
/// hook cwd still blocks even when the session also wrote another worktree.
#[test]
fn red_primary_still_blocks_when_another_worktree_was_written() {
    let primary_red = "max_attempts = 50\n\n[[check]]\nname = \"primary-red\"\n\
                       cmd = \"echo ran > primary-ran.txt; exit 1\"\n";
    let f = Fixture::new(primary_red, &marker_fail_toml());
    let tp = f.transcript(&[
        edit(&f.wt.join("session_edit.rs")),
        edit(&f.primary.join("seed.rs")),
    ]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_eq!(
        decision, "block",
        "the cwd's red check must block; out={out:?} err={err:?}"
    );
    assert!(
        reason.contains("primary-red"),
        "the block must name the cwd's red check; reason={reason:?}"
    );
    assert!(
        !f.wt.join(MARKER).exists(),
        "the other worktree's check must not run; err={err:?}"
    );
    assert_not_named(&f.wt, &out, &err);
}

/// Re-scoped by user rulings 2026-11-08 (module docs). Was
/// `wrote_files_but_empty_check_set_blocks_naming_roots`: writes only in the
/// worktree + empty check sets blocked, naming both roots. Now: writes only in
/// the worktree are not the cwd's writes, so the stop allows without naming
/// it; a write in the cwd itself with an empty check set still blocks, naming
/// the cwd (unchanged for the cwd).
#[test]
fn wrote_files_but_empty_check_set_blocks_only_for_the_primary_root() {
    let empty = "max_attempts = 50\n";
    let f = Fixture::new(empty, empty);
    let tp = f.transcript(&[edit(&f.wt.join("session_edit.rs"))]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_ne!(
        decision, "block",
        "writes only in another worktree must not block; reason={reason:?} err={err:?}"
    );
    assert_not_named(&f.wt, &out, &err);

    let tp = f.transcript(&[
        edit(&f.wt.join("session_edit.rs")),
        edit(&f.primary.join("seed.rs")),
    ]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_eq!(
        decision, "block",
        "primary written, check set empty: must block. out={out:?} err={err:?}"
    );
    assert!(
        reason.contains(&f.primary.display().to_string()),
        "reason must name the primary root; reason={reason:?}"
    );
}

/// Re-scoped by user rulings 2026-11-08 (module docs). Was
/// `written_root_gone_blocks_naming_the_root`: an unresolvable written root
/// outside the cwd blocked. donegate no longer resolves roots outside the
/// cwd, so such a write is not looked at: the stop allows (the cwd's green
/// check ran) and the path is not named.
#[test]
fn written_root_gone_outside_cwd_is_not_looked_at() {
    let f = Fixture::new(&exit0_toml(), &exit0_toml());
    // user ruling 2026-10-27: a gone dir under a NON-repo base is now excluded;
    // this keeps its property (unresolvable written root blocks, naming it) with
    // a gone dir whose nearest existing ancestor git cannot enter (mode 000).
    let locked = f.home.join("gone-root-4711");
    let gone = locked.join("gone").join("x.rs");
    let tp = f.transcript(&[edit(&gone)]);
    let _unlock = LockedDir::new(&locked);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_ne!(
        decision, "block",
        "a write outside the cwd must not be looked at. reason={reason:?} err={err:?}"
    );
    assert!(
        !out.contains("gone-root-4711") && !err.contains("gone-root-4711"),
        "the outside path must not be named; out={out:?} err={err:?}"
    );
}

/// Re-scoped by user rulings 2026-11-08 (module docs). Was
/// `written_root_corrupt_gitfile_blocks_naming_the_root` (re-anchored earlier
/// for backlog 775e5bc8): a written directory outside the cwd whose git root
/// could not be determined blocked. Now it is not looked at: allow, not named.
#[test]
fn written_root_corrupt_gitfile_outside_cwd_is_not_looked_at() {
    let f = Fixture::new(&exit0_toml(), &exit0_toml());
    let plain = f.home.join("plain-dir-4712");
    std::fs::create_dir_all(&plain).unwrap();
    std::fs::write(plain.join(".git"), "gitdir: /nonexistent/harness-test\n").unwrap();
    std::fs::write(plain.join("x.rs"), "fn x() {}\n").unwrap();
    let tp = f.transcript(&[edit(&plain.join("x.rs"))]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_ne!(
        decision, "block",
        "a write outside the cwd must not be looked at. reason={reason:?} err={err:?}"
    );
    assert!(
        !out.contains("plain-dir-4712") && !err.contains("plain-dir-4712"),
        "the outside path must not be named; out={out:?} err={err:?}"
    );
}

/// Fail-closed for the one thing donegate still reads (added for the
/// 2026-11-08 rulings): an unreadable session transcript means whether the
/// cwd was written cannot be determined — the stop blocks.
#[test]
fn unreadable_transcript_blocks() {
    let f = Fixture::new(&exit0_toml(), &exit0_toml());
    let tp = f.transcript(&[edit(&f.primary.join("seed.rs"))]);
    let _lock = LockedFile::new(&tp);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_eq!(
        decision, "block",
        "an unreadable transcript must block. out={out:?} err={err:?}"
    );
    assert!(
        reason.contains("cannot be determined"),
        "reason must say it cannot be determined; reason={reason:?}"
    );
}

/// Mode 000 on construction, 0o644 restored on drop.
struct LockedFile(PathBuf);

impl LockedFile {
    fn new(p: &Path) -> LockedFile {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o000)).unwrap();
        LockedFile(p.to_path_buf())
    }
}

impl Drop for LockedFile {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o644));
    }
}

fn primary_marker_toml() -> String {
    format!(
        "max_attempts = 50\n\n[[check]]\nname = \"primary-ok\"\ncmd = \"echo ran > {MARKER}; exit 0\"\n"
    )
}

/// Verdicts logged to `<HOME>/.donegate/state/log.jsonl` for this session.
fn logged_verdicts(f: &Fixture) -> Vec<String> {
    std::fs::read_to_string(f.home.join(".donegate/state/log.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| v.get("verdict").and_then(|d| d.as_str()).map(String::from))
        .collect()
}

/// user ruling 2026-11-30 (backlog 49ec9e90): a transcript that was READ and
/// records no write under the hook cwd (only a Read) allows AND skips the cwd's
/// checks, logging `no-writes-in-cwd`. The allow is not vacuous: the log names
/// the skip, and the primary tree's check marker is absent (it did not run).
#[test]
fn session_with_no_writes_in_cwd_allows_and_skips_checks() {
    let f = Fixture::new(&primary_marker_toml(), &marker_fail_toml());
    let tp = f.transcript(&[read(&f.wt.join("session_edit.rs"))]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_ne!(
        decision, "block",
        "no recorded writes must allow; reason={reason:?} out={out:?}"
    );
    let verdicts = logged_verdicts(&f);
    assert!(
        verdicts.iter().any(|v| v == "no-writes-in-cwd"),
        "the allow must be logged as no-writes-in-cwd; verdicts={verdicts:?} err={err:?}"
    );
    assert!(
        !f.primary.join(MARKER).exists(),
        "Known(false) wrote_in_cwd must skip the cwd's checks; err={err:?}"
    );
}

/// CONTROL for the skip above: the same fixture, but the session DID write under
/// the primary cwd, so the cwd's check runs and is not skipped.
#[test]
fn session_with_write_in_cwd_runs_checks() {
    let f = Fixture::new(&primary_marker_toml(), &marker_fail_toml());
    let tp = f.transcript(&[edit(&f.primary.join("seed.rs"))]);
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_ne!(
        decision, "block",
        "green primary check must allow; reason={reason:?} out={out:?}"
    );
    assert!(
        f.primary.join(MARKER).exists(),
        "a write under the cwd must run the cwd's check; err={err:?}"
    );
    assert!(
        !logged_verdicts(&f).iter().any(|v| v == "no-writes-in-cwd"),
        "must not be logged as no-writes-in-cwd"
    );
}

/// UNDETERMINED: no transcript to read (missing `transcript_path`) is not an
/// observation of "wrote nothing", so the cwd's checks still run.
#[test]
fn missing_transcript_still_runs_checks() {
    let f = Fixture::new(&primary_marker_toml(), &marker_fail_toml());
    let missing = f.home.join("no-such-transcript.jsonl");
    let (decision, reason, out, err) = f.stop(&f.primary, &missing);
    assert_ne!(
        decision, "block",
        "green primary check must allow; reason={reason:?} out={out:?}"
    );
    assert!(
        f.primary.join(MARKER).exists(),
        "missing transcript is undetermined: the check must run; err={err:?}"
    );
    assert!(
        !logged_verdicts(&f).iter().any(|v| v == "no-writes-in-cwd"),
        "must not be logged as no-writes-in-cwd"
    );
}

/// UNDETERMINED: an empty `transcript_path` string likewise runs the checks.
#[test]
fn empty_transcript_path_still_runs_checks() {
    let f = Fixture::new(&primary_marker_toml(), &marker_fail_toml());
    let (decision, reason, out, err) = f.stop(&f.primary, Path::new(""));
    assert_ne!(
        decision, "block",
        "green primary check must allow; reason={reason:?} out={out:?}"
    );
    assert!(
        f.primary.join(MARKER).exists(),
        "empty transcript_path is undetermined: the check must run; err={err:?}"
    );
}

/// user ruling 2026-10-27: the session wrote into a linked worktree that was
/// removed before any resolve recorded it (isolated HOME, so no store record).
/// Its directory is gone under a base that is positively outside every repo:
/// the path is excluded, so the stop must NOT block with undetermined roots.
/// RED on the unfixed code. The mode-000 control above still blocks.
#[test]
fn removed_unrecorded_worktree_under_non_repo_base_does_not_block() {
    let f = Fixture::new(&exit0_toml(), &exit0_toml());
    let out = harness_core::git_env::scrub(&mut Command::new("git"))
        .arg("-C")
        .arg(&f.home)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(128), "precondition: {out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("not a git repository (or any of the parent directories)"),
        "precondition: home must be outside every repo: {out:?}"
    );
    let rm = f.home.join("rm-wt");
    git(
        &f.primary,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "rm-branch",
            rm.to_str().unwrap(),
        ],
    );
    let written = rm.join("src").join("a.rs");
    std::fs::create_dir_all(written.parent().unwrap()).unwrap();
    std::fs::write(&written, "fn f() {}\n").unwrap();
    let tp = f.transcript(&[edit(&written)]);
    git(
        &f.primary,
        &["worktree", "remove", "--force", rm.to_str().unwrap()],
    );
    assert!(!rm.exists(), "precondition: the worktree dir must be gone");
    assert!(
        !f.home.join(".harness/worktree-origins.jsonl").exists(),
        "precondition: no worktree-origin record"
    );
    let (decision, reason, out, err) = f.stop(&f.primary, &tp);
    assert_ne!(
        decision, "block",
        "a write into a removed worktree under a non-repo base must not block; \
         reason={reason:?} out={out:?} err={err:?}"
    );
    assert!(
        !reason.contains("roots cannot be determined") && !out.contains("cannot be determined"),
        "must not report undetermined roots; reason={reason:?} out={out:?}"
    );
}
