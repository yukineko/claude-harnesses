#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! next-claim-promote spec R4 (kind = guard): regression guard for
//! `backlog next --claim` — (1) a project lock held by another session stops
//! the claim AND the want promotion; (2) an answered, unconsumed ask outranks a
//! ready want and that call promotes nothing.
//!
//! Written by a test author independent of the implementer (CLAUDE.md 2(a)).
//! PASS is expected before the implementation (promotion does not exist yet).
//!
//! The ask store lives under the ACCOUNT home, not `$HOME`, so test (2) needs
//! `--features test-grant-dir` (`FDE_TEST_GRANT_HOME` redirects it). Without the
//! feature it is reported as IGNORED rather than writing to the real store:
//!   cargo test -p backlog --features test-grant-dir \
//!     --test next_claim_promote_r4_guard_20261223

mod want_support;
use want_support::*;

use std::path::Path;
use std::process::{Command, Stdio};

const SESSION_A: &str = "r4-session-a";
const SESSION_B: &str = "r4-session-b";
const SESSION_C: &str = "r4-session-c";

/// Like `want_support::run`, with the calling session pinned and the account
/// home (ask store, feature builds) redirected into the fixture.
fn run_as(fx: &Fx, session: &str, args: &[&str]) -> (i32, String, String) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_backlog"));
    harness_core::git_env::scrub(&mut c);
    let out = c
        .args(args)
        .env("HOME", &fx.home)
        .env("FDE_TEST_GRANT_HOME", &fx.home)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("CLAUDE_CODE_SESSION_ID", session)
        .env_remove("BACKLOG_DISABLE")
        .current_dir(&fx.linked)
        .stdin(Stdio::null())
        .output()
        .expect("backlog runs");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn project(fx: &Fx) -> &str {
    fx.linked.to_str().unwrap()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// File a p2 issue through the real `backlog add` gate and return its id.
/// Needs the scripts that `ready_want` commits.
fn add_p2(fx: &Fx, title: &str) -> String {
    let (c, o, e) = run_as(
        fx,
        SESSION_A,
        &[
            "add",
            "--title",
            title,
            "--project",
            project(fx),
            "--priority",
            "p2",
            "--repro-test",
            "bash tests/red.sh",
        ],
    );
    assert_eq!(c, 0, "setup: issue add: {o:?} {e:?}");
    commit_all(fx, "issue");
    task_id(fx, title)
}

fn task_id(fx: &Fx, title: &str) -> String {
    let doc: toml::Table = toml::from_str(&read(&tasks_path(&fx.linked))).unwrap();
    doc.values()
        .filter_map(|v| v.as_array())
        .flatten()
        .find(|t| t.get("title").and_then(|v| v.as_str()) == Some(title))
        .and_then(|t| t.get("id"))
        .and_then(|v| v.as_str())
        .unwrap_or_else(|| panic!("no task titled {title:?}"))
        .to_string()
}

fn claimed_id(stdout: &str) -> String {
    let v: serde_json::Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("stdout must be task JSON ({e}): {stdout:?}"));
    v["id"].as_str().expect("task id").to_string()
}

/// R4 (1).
///
/// Does NOT prove: anything about concurrent (racing) claim/acquire, lock
/// expiry, or a lock taken between the check and the promotion; nor that the
/// claim ledger holds no trace for the not-yet-existing want task.
///
/// The control claim names the p2 past a ready want, so it passes
/// `--out-of-order` (33a86b1b). Pre-fix that control fails with exit 2
/// (unknown argument); the lock refusal above it is still observed.
#[test]
fn held_lock_refuses_claim_and_leaves_want_and_tasks_untouched() {
    let fx = fixture();
    let want_id = ready_want(&fx, "lock guard want");
    let p2 = add_p2(&fx, "lock guard p2 issue");

    let (c, o, e) = run_as(
        &fx,
        SESSION_A,
        &[
            "lock",
            "acquire",
            "--session-id",
            SESSION_A,
            "--project",
            project(&fx),
        ],
    );
    assert_eq!(c, 0, "setup: lock acquire: {o:?} {e:?}");
    let wants_before = read(&wants_path(&fx.linked));
    let tasks_before = read(&tasks_path(&fx.linked));

    let (c, o, e) = run_as(
        &fx,
        SESSION_B,
        &["next", "--claim", "--project", project(&fx)],
    );
    assert_ne!(c, 0, "a held lock must refuse the claim: {o:?} {e:?}");
    assert!(
        format!("{o}{e}").contains(SESSION_A),
        "the refusal must be about the lock and name its holder: {o:?} {e:?}"
    );
    assert!(o.trim().is_empty(), "nothing may be handed out: {o:?}");
    assert_eq!(
        read(&wants_path(&fx.linked)),
        wants_before,
        "wants.toml changed"
    );
    assert_eq!(
        read(&tasks_path(&fx.linked)),
        tasks_before,
        "tasks.toml changed"
    );
    assert_eq!(want_status(&fx, &want_id), "ready");

    // Control: release, and the p2 is still unleased (claimable by a third
    // session), so the refused call had not claimed it.
    let (c, o, e) = run_as(
        &fx,
        SESSION_A,
        &["lock", "release", "--project", project(&fx)],
    );
    assert_eq!(c, 0, "setup: lock release: {o:?} {e:?}");
    let (c, o, e) = run_as(
        &fx,
        SESSION_C,
        &[
            "next",
            "--claim",
            "--id",
            &p2,
            "--project",
            project(&fx),
            "--out-of-order",
            "control: name the p2 past the ready want",
        ],
    );
    assert_eq!(c, 0, "control: p2 claimable after release: {o:?} {e:?}");
    assert_eq!(claimed_id(&o), p2);
}

/// Control for (1): the same fixture without a lock does claim, so the refusal
/// above is caused by the lock. Which item is claimed is deliberately not
/// asserted (p2 before the implementation, the promoted want after).
///
/// Does NOT prove: the ordering between the want and the p2 (spec R1).
#[test]
fn control_without_lock_the_same_fixture_claims() {
    let fx = fixture();
    ready_want(&fx, "no lock want");
    add_p2(&fx, "no lock p2 issue");
    let (c, o, e) = run_as(
        &fx,
        SESSION_B,
        &["next", "--claim", "--project", project(&fx)],
    );
    assert_eq!(c, 0, "without a lock the claim succeeds: {o:?} {e:?}");
    assert!(!claimed_id(&o).is_empty());
}

fn answer_all_asks(dir: &Path) -> usize {
    let mut n = 0;
    for entry in std::fs::read_dir(dir).expect("ask store under the temp home") {
        let p = entry.unwrap().path();
        if p.is_dir() {
            n += answer_all_asks(&p);
        } else if p.extension().is_some_and(|x| x == "json") {
            let mut v: serde_json::Value = serde_json::from_str(&read(&p)).unwrap();
            v["status"] = "answered".into();
            v["answer"] = "Option A".into();
            std::fs::write(&p, serde_json::to_vec_pretty(&v).unwrap()).unwrap();
            n += 1;
        }
    }
    n
}

/// R4 (2), verifier F8.
///
/// Does NOT prove: that the next call (ask consumed) promotes the want; the
/// behaviour with several answered asks; that the real PostToolUse hook writes
/// this record shape (the test plays the hook, as `mux_claim_order.rs` does);
/// or anything about an unreadable ask store.
///
/// The want is filed after the setup claim by id (33a86b1b: a ready want
/// would refuse that claim). Passes before and after the change.
#[test]
#[cfg_attr(
    not(feature = "test-grant-dir"),
    ignore = "needs --features test-grant-dir (the ask store is under the account home)"
)]
fn answered_ask_task_is_claimed_first_and_want_is_not_promoted() {
    // Never touch the real account-home store, even under `--ignored`.
    assert!(
        cfg!(feature = "test-grant-dir"),
        "run with --features test-grant-dir"
    );
    let fx = fixture();
    commit_scripts(&fx);
    add_p2(&fx, "older pending p2");
    let asked = add_p2(&fx, "p2 that parks");
    let (c, o, e) = run_as(&fx, SESSION_A, &["next", "--project", project(&fx)]);
    assert_eq!(c, 0, "setup: next: {o:?} {e:?}");
    assert!(
        o.contains("older pending p2"),
        "setup: without the ask the other task is first: {o:?}"
    );

    // Seam probe BEFORE anything can write an ask record: put a plain file where
    // the redirected store would be. A binary that really honours the seam must
    // refuse to claim; one built without the feature (e.g. `target/debug/backlog`
    // overwritten by a concurrent build) does not, and we stop before `park`
    // writes into the real account home.
    let store = fx.home.join(".backlog").join("asks");
    std::fs::create_dir_all(store.parent().unwrap()).unwrap();
    std::fs::write(&store, "not a directory").unwrap();
    let claim_asked = ["next", "--claim", "--id", &asked, "--project", project(&fx)];
    let (c, o, e) = run_as(&fx, SESSION_A, &claim_asked);
    assert_ne!(
        c, 0,
        "the binary does not read the temp ask store (built without test-grant-dir?): {o:?} {e:?}"
    );
    std::fs::remove_file(&store).unwrap();

    let (c, o, e) = run_as(&fx, SESSION_A, &claim_asked);
    assert_eq!(c, 0, "setup: claim by id: {o:?} {e:?}");
    let question = fx.home.join("question.txt");
    std::fs::write(&question, "Which option?\n").unwrap();
    let (c, o, e) = run_as(
        &fx,
        SESSION_A,
        &[
            "ask",
            "park",
            "--task",
            &asked,
            "--question-file",
            question.to_str().unwrap(),
        ],
    );
    assert_eq!(c, 0, "setup: park: {o:?} {e:?}");
    assert!(
        answer_all_asks(&fx.home.join(".backlog").join("asks")) > 0,
        "setup: an ask record must exist"
    );

    // Filed only now: a ready want outranks the p2 named by id above.
    // `ready_want` inline: it would commit the scripts a second time.
    let title = "ask guard want";
    let (c, o, e) = want_add(&fx, &fx.linked, title);
    assert_eq!(c, 0, "setup: want add: {o:?} {e:?}");
    commit_all(&fx, "wants");
    let want_id = want_id(&fx, title);
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &want_id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "setup: want ready: {o:?} {e:?}");
    commit_all(&fx, "ready");
    let (c, o, e) = run_as(
        &fx,
        SESSION_B,
        &["next", "--claim", "--project", project(&fx)],
    );
    assert_eq!(c, 0, "claim must succeed: {o:?} {e:?}");
    assert_eq!(claimed_id(&o), asked, "the answered task comes first");
    assert_eq!(want_status(&fx, &want_id), "ready", "want was promoted");
    assert!(
        !read(&tasks_path(&fx.linked)).contains("want:"),
        "a want task was created"
    );

    // Control: the want really was promotable, so the above is not vacuous.
    let (c, o, e) = want(&fx, &fx.linked, &["promote", &want_id]);
    assert_eq!(c, 0, "control promote: {o:?} {e:?}");
    assert!(read(&tasks_path(&fx.linked)).contains("want:"));
}
