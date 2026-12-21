#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §6 tests 10-12, §8: promote goes through the
//! `backlog add` repro gate, is gated on the issue queue (driver promotes a
//! ready want only when `backlog next` is p2 or empty), tags the task
//! `want:<ID>` + p1, is idempotent, and completion is written back.
//!
//! SPEC GAP (test 12): the spec says `fde intake done` writes the done/blocked
//! state back, but defines no `backlog`-side command. These tests therefore
//! drive the minimal explicit `want done ID` (queued -> done); the
//! backlog-done/fail automatic write-back is NOT covered here.

mod want_support;
use want_support::*;

fn tasks_text(fx: &Fx) -> String {
    std::fs::read_to_string(tasks_path(&fx.linked)).unwrap()
}

/// File an issue of the given priority through the real `backlog add` gate.
fn add_issue(fx: &Fx, title: &str, prio: &str) {
    let (c, o, e) = run(
        fx,
        &fx.linked,
        &[
            "add",
            "--title",
            title,
            "--project",
            fx.linked.to_str().unwrap(),
            "--priority",
            prio,
            "--repro-test",
            "bash tests/red.sh",
        ],
    );
    assert_eq!(c, 0, "control: issue add must succeed: {o:?} {e:?}");
    commit_all(fx, "issue");
}

fn backlog_next(fx: &Fx) -> String {
    let (_, o, e) = run(
        fx,
        &fx.linked,
        &["next", "--project", fx.linked.to_str().unwrap()],
    );
    format!("{o}{e}")
}

/// Fixture-validity control (passes today by design): the issue-side helpers
/// these tests rely on really work in the temp repo, so a later failure is
/// about `want`, not about the fixture.
#[test]
fn fixture_issue_side_controls_work() {
    let fx = fixture();
    commit_scripts(&fx);
    add_issue(&fx, "p1 control", "p1");
    assert!(backlog_next(&fx).contains("p1 control"));
}

#[test]
fn promote_refused_for_non_ready_want() {
    let fx = fixture();
    let id = captured_want(&fx, "not ready yet");
    let tasks_before = tasks_text(&fx);
    let (c, o, e) = want(&fx, &fx.linked, &["promote", &id]);
    assert_ne!(c, 0, "captured want must not promote: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "captured");
    assert_eq!(tasks_text(&fx), tasks_before, "tasks.toml untouched");
    assert!(!tasks_text(&fx).contains("want:"));

    // positive control: after ready, the same command promotes.
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "control ready: {o:?} {e:?}");
    let (c, o, e) = want(&fx, &fx.linked, &["promote", &id]);
    assert_eq!(c, 0, "control: ready want promotes: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "queued");
}

#[test]
fn promote_next_does_not_promote_while_p1_issue_pending() {
    let fx = fixture();
    let id = ready_want(&fx, "wait your turn");
    add_issue(&fx, "urgent p1 bug", "p1");
    assert!(
        backlog_next(&fx).contains("urgent p1 bug"),
        "control: the p1 issue is what `backlog next` returns"
    );
    let tasks_before = tasks_text(&fx);
    let (_c, o, e) = want(&fx, &fx.linked, &["promote", "--next"]);
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "ready", "out={o:?} err={e:?}");
    assert_eq!(tasks_text(&fx), tasks_before, "no task may be added");
    assert!(!tasks_text(&fx).contains(&format!("want:{id}")));
}

#[test]
fn promote_next_does_not_promote_while_p0_issue_pending() {
    let fx = fixture();
    let id = ready_want(&fx, "behind p0");
    add_issue(&fx, "broken main", "p0");
    let (_c, o, e) = want(&fx, &fx.linked, &["promote", "--next"]);
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "ready", "out={o:?} err={e:?}");
    assert!(!tasks_text(&fx).contains("want:"));
}

#[test]
fn promote_next_with_only_p2_pending_promotes_one_as_p1_tagged() {
    let fx = fixture();
    let id = ready_want(&fx, "ahead of p2");
    let id2 = {
        let (c, o, e) = want_add(&fx, &fx.linked, "second ready want");
        assert_eq!(c, 0, "{o:?} {e:?}");
        commit_all(&fx, "w2");
        let id2 = want_id(&fx, "second ready want");
        let (c, o, e) = want(
            &fx,
            &fx.linked,
            &["ready", &id2, "--repro-test", "bash tests/red.sh"],
        );
        assert_eq!(c, 0, "{o:?} {e:?}");
        commit_all(&fx, "r2");
        id2
    };
    add_issue(&fx, "low prio chore", "p2");

    let (c, o, e) = want(&fx, &fx.linked, &["promote", "--next"]);
    assert_eq!(c, 0, "p2-only queue: promote must succeed: {o:?} {e:?}");

    let t = tasks_text(&fx);
    let promoted: Vec<&String> = [&id, &id2]
        .into_iter()
        .filter(|i| t.contains(&format!("want:{i}")))
        .collect();
    assert_eq!(promoted.len(), 1, "exactly one want promoted: {t}");
    let pid = promoted[0].clone();
    assert!(t.contains("p1"), "promoted task is tagged p1: {t}");
    assert_eq!(want_status(&fx, &pid), "queued");
    let other = if pid == id { &id2 } else { &id };
    assert_eq!(want_status(&fx, other), "ready", "one per call");

    // order: the promoted want's task now outranks the p2 issue.
    let n = backlog_next(&fx);
    assert!(
        !n.contains("low prio chore"),
        "promoted p1 task must be next, not the p2 chore: {n:?}"
    );
    assert!(
        n.contains(&format!("want:{pid}"))
            || n.contains("ahead of p2")
            || n.contains("second ready want"),
        "{n:?}"
    );
}

#[test]
fn promote_next_with_empty_issue_queue_promotes() {
    let fx = fixture();
    let id = ready_want(&fx, "only want");
    let (c, o, e) = want(&fx, &fx.linked, &["promote", "--next"]);
    assert_eq!(c, 0, "{o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "queued");
    assert!(tasks_text(&fx).contains(&format!("want:{id}")));
}

#[test]
fn promote_is_idempotent_by_want_tag() {
    let fx = fixture();
    let id = ready_want(&fx, "once only");
    let (c, o, e) = want(&fx, &fx.linked, &["promote", &id]);
    assert_eq!(c, 0, "control first promote: {o:?} {e:?}");
    commit_all(&fx, "promoted");
    let tag = format!("want:{id}");
    let count = |t: &str| t.matches(&tag).count();
    let first = count(&tasks_text(&fx));
    assert!(first >= 1, "control: tag present after first promote");

    let _ = want(&fx, &fx.linked, &["promote", &id]);
    let _ = want(&fx, &fx.linked, &["promote", "--next"]);
    assert_eq!(
        count(&tasks_text(&fx)),
        first,
        "re-running promote must not add a second task"
    );
    assert_eq!(want_status(&fx, &id), "queued");
}

#[test]
fn want_done_marks_queued_want_done_and_unknown_id_exits_2() {
    let fx = fixture();
    let id = ready_want(&fx, "finish me");
    let (c, o, e) = want(&fx, &fx.linked, &["promote", &id]);
    assert_eq!(c, 0, "control promote: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "queued");

    let (c, o, e) = want(&fx, &fx.linked, &["done", "no-such-id"]);
    assert_eq!(c, 2, "unknown id: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "queued");

    let (c, o, e) = want(&fx, &fx.linked, &["done", &id]);
    assert_eq!(c, 0, "done on a queued want: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "done");
}
