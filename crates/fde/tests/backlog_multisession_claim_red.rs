// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED for the backlog task "fde: split one target's requirements across
//! sessions" (user decision 2026-12-12: 「つくるので次の課題として」).
//!
//! Piece 1 of 3 (per-requirement claim). The other two pieces (holder-only
//! `fde evidence`; only the registering session or a session-master runs the
//! final confirmation / merge / push, with the fde-parallel batch barrier
//! enforced across sessions) are NOT covered here yet; they are listed in the
//! backlog notes.
//!
//! Contract fixed here (change it here and in the implementation together):
//!   - the session id is read from the env var `CLAUDE_CODE_SESSION_ID`
//!     (same variable `harness_core::repeat::session_id` reads);
//!   - `fde run claim --req ID [TARGET]` exits 0 and takes a lease for ID;
//!   - a second claim of the same requirement from another session exits
//!     non-zero while the lease is held;
//!   - `fde run next` from another session does not list a claimed
//!     requirement in `parallel.red` / `parallel.green`.
//!
//! No `fde evidence` is run: the ratified fixture leaves R1 and R2 in `red`.

mod common;

use std::path::Path;
use std::process::Output;

use serde_json::Value;

use common::{code, run_fde_with_env, show, stdout, Engagement};

const SESSION_VAR: &str = "CLAUDE_CODE_SESSION_ID";

fn as_session(e: &Engagement, session: &str, args: &[&str]) -> Output {
    run_fde_with_env(
        &e.repo.root,
        &e.state.path,
        args,
        &[(SESSION_VAR, Path::new(session))],
    )
}

fn parallel_red(out: &Output) -> Vec<String> {
    let v: Value = serde_json::from_str(stdout(out).trim())
        .unwrap_or_else(|err| panic!("fde run next must print JSON ({err}): {}", show(out)));
    v.get("parallel")
        .and_then(|p| p.get("red"))
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("parallel.red must be an array: {v}"))
        .iter()
        .map(|x| x.as_str().unwrap_or_default().to_string())
        .collect()
}

#[test]
#[ignore = "RED(573d0e44): fde run claim missing"]
fn a_second_session_cannot_claim_a_held_requirement() {
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);

    let first = as_session(&e, "sess-a", &["run", "claim", "--req", "R1"]);
    assert_eq!(
        code(&first),
        Some(0),
        "first claim of R1 by sess-a must succeed: {}",
        show(&first)
    );

    let second = as_session(&e, "sess-b", &["run", "claim", "--req", "R1"]);
    let c = code(&second);
    assert!(
        c.is_some() && c != Some(0),
        "second claim of R1 by sess-b must be refused (non-zero exit): {}",
        show(&second)
    );
}

#[test]
#[ignore = "RED(573d0e44): fde run claim missing"]
fn run_next_of_another_session_excludes_a_claimed_requirement() {
    let e = Engagement::ratified(&[("R1", "first"), ("R2", "second")]);

    let claim = as_session(&e, "sess-a", &["run", "claim", "--req", "R1"]);
    assert_eq!(
        code(&claim),
        Some(0),
        "premise: claim of R1 by sess-a must succeed: {}",
        show(&claim)
    );

    let next = as_session(&e, "sess-b", &["run", "next"]);
    assert_eq!(code(&next), Some(0), "fde run next: {}", show(&next));
    let red = parallel_red(&next);
    assert!(
        !red.iter().any(|r| r == "R1"),
        "R1 is claimed by sess-a, so sess-b's parallel.red must not list it: {red:?}"
    );
    assert!(
        red.iter().any(|r| r == "R2"),
        "premise: unclaimed R2 stays in sess-b's parallel.red: {red:?}"
    );
}
