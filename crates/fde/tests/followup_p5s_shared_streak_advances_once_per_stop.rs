// Integration test: unwrap/expect/panic are intended in test code.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Follow-up P5-S (push review push-review-1d7fa5ca2): autoflow's Stop hook
//! and `fde stop-gate` (P-condukt) share `~/.autoflow/state/<session>.json`
//! (decision D-5) including `condukt_no_progress_streak`. With both hooks
//! registered, a no-progress Stop must advance the streak ONCE, not once per
//! hook (else the stuck escalation fires at half the threshold).
//!
//! Method: the same stalled run (2 pending tasks, never progressing) is driven
//! for N Stops (a) with `fde stop-gate` alone and (b) with `autoflow stop`
//! then `fde stop-gate` per Stop, in separate sandboxes with the same session
//! id. The streak after each Stop must be equal.
//!
//! OBSERVED (sequential order autoflow -> fde): the hypothesised DOUBLE advance
//! does not occur. Instead autoflow's `mark_running` makes fde see no pending
//! task, so fde moves the phase to `done` and the streak stays 0
//! (alone=[0,1,2] vs both=[0,0,0]): the stuck escalation can never fire with
//! both hooks in this order. This test pins that the streak progression must
//! not depend on whether autoflow's hook is also registered. Needs the `autoflow` binary
//! built next to `fde` (`cargo build -p autoflow`); a missing binary FAILS the
//! test loudly (it is not a silent skip).

mod common;
mod stage3_p4_support;
mod stage3_p5_support;

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use stage3_p5_support::*;

const SESSION: &str = "p5s-session";
const NARROW_PATH: &str = "/usr/bin:/bin";

fn autoflow_bin() -> PathBuf {
    let fde = PathBuf::from(env!("CARGO_BIN_EXE_fde"));
    let p = fde.parent().unwrap().join("autoflow");
    assert!(
        p.exists(),
        "autoflow binary not built at {} (run `cargo build -p autoflow`)",
        p.display()
    );
    p
}

fn run_autoflow(env: &Env) {
    let mut child = harness_core::git_env::scrub(&mut Command::new(autoflow_bin()))
        .arg("stop")
        .current_dir(&env.f.project)
        .env("HOME", env.home())
        .env("PATH", NARROW_PATH)
        .env("CLAUDE_CODE_SESSION_ID", SESSION)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn autoflow stop");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(env.f.payload(false).to_string().as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(0), "autoflow exit");
}

fn streak(env: &Env) -> u64 {
    env.state_value()
        .and_then(|v| v.get("condukt_no_progress_streak").and_then(|s| s.as_u64()))
        .unwrap_or(0)
}

fn stalled(both: bool, stops: usize) -> Vec<u64> {
    let env = Env::for_session(SESSION);
    env.write_phase("continuing");
    env.pending(2);
    let mut out = Vec::new();
    for _ in 0..stops {
        // A stalled run: the same 2 tasks are pending again at every Stop
        // (an interrupted worker left them; the prior Stop's `running` mark
        // has gone stale).
        env.pending(2);
        if both {
            run_autoflow(&env);
        }
        let o = env.f.run_with_path(NARROW_PATH, false);
        println!("both={both} fde: {} phase={:?}", o.dbg(), env.phase());
        out.push(streak(&env));
    }
    out
}

#[test]
#[ignore = "RED(ec77f69d): backlog ec77f69d"]
fn streak_advances_once_per_stop_with_both_hooks() {
    let alone = stalled(false, 3);
    let both = stalled(true, 3);
    println!("alone={alone:?} both={both:?}");
    assert!(
        alone.iter().any(|s| *s > 0),
        "control: the streak must advance at all in a stalled run: {alone:?}"
    );
    assert_eq!(
        alone, both,
        "streak per Stop: fde alone {alone:?} vs autoflow+fde {both:?}"
    );
}
