#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! docs/specs/wants-list.md §6 tests 8-9, §5: `want ready ID --repro-test CMD`
//! makes a want `ready` only when CMD (runner allowlist, run at HEAD) FAILS
//! behaviourally. Exit 0, non-allowlisted or untracked CMD: not ready, exit != 0.

mod want_support;
use want_support::*;

#[test]
fn ready_when_cmd_fails_behaviourally() {
    let fx = fixture();
    let id = captured_want(&fx, "needs red");
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "failing RED script must make it ready: {o:?} {e:?}");
    assert_eq!(want_status(&fx, &id), "ready");
    let store = std::fs::read_to_string(wants_path(&fx.linked)).unwrap();
    assert!(
        store.contains("tests/red.sh"),
        "RED command recorded: {store}"
    );
    // `want next` now offers it.
    let (c, o, _) = want_next(&fx, &fx.linked);
    assert_eq!(c, 0);
    assert!(o.contains(&id), "ready want must be next: {o:?}");
}

#[test]
fn ready_refused_when_cmd_passes() {
    let fx = fixture();
    let id = captured_want(&fx, "green already");
    // positive control: the same want becomes ready with the RED script.
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/green.sh"],
    );
    assert_ne!(c, 0, "exit-0 command is not a reproduction: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "captured");
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "control: red script must succeed: {o:?} {e:?}");
}

#[test]
fn ready_refused_for_non_allowlisted_command() {
    let fx = fixture();
    let id = captured_want(&fx, "bad runner");
    // `false` exits nonzero, so a naive runner would call it a reproduction.
    let (c, o, e) = want(&fx, &fx.linked, &["ready", &id, "--repro-test", "false"]);
    assert_ne!(c, 0, "non-allowlisted command must be refused: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "captured");
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "control: allowlisted RED must succeed: {o:?} {e:?}");
}

#[test]
fn ready_refused_for_untracked_or_missing_script() {
    let fx = fixture();
    let id = captured_want(&fx, "missing script");
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/nope.sh"],
    );
    assert_ne!(c, 0, "undeterminable run must not ready: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(want_status(&fx, &id), "captured");
    let (c, _, _) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "control");
}

#[test]
fn ready_unknown_id_exits_2() {
    let fx = fixture();
    let id = captured_want(&fx, "control want");
    let before = std::fs::read(wants_path(&fx.linked)).unwrap();
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", "no-such-id", "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 2, "unknown id: {o:?} {e:?}");
    assert!(!e.contains("unrecognized subcommand"), "{e:?}");
    assert_eq!(std::fs::read(wants_path(&fx.linked)).unwrap(), before);
    // positive control: the real id is accepted.
    let (c, o, e) = want(
        &fx,
        &fx.linked,
        &["ready", &id, "--repro-test", "bash tests/red.sh"],
    );
    assert_eq!(c, 0, "control: {o:?} {e:?}");
}
