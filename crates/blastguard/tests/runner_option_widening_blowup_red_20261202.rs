#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! RED 2026-12-02: the runner-option widening in the uncommitted fix for
//! review2 (runner_wrapper `form_starts`, which follows both "option takes a
//! value" and "option takes none" readings) grows exponentially with the number
//! of options before the sub-command. Observed by the main session through the
//! hook binary (scratchpad blowup.py, 2026-12-02): `cat x.py | uv -q×n run
//! python` took n=28 0.27s, n=32 1.30s, n=34 3.17s, n=36 9.23s (all Deny).
//! A PreToolUse hook that a 40-word command can stall for minutes is a hang.
//!
//! Does NOT prove: linear cost for other wrappers or for other analysis paths;
//! only that this input shape stays bounded and still Deny.

use blastguard::detect::detect;
use blastguard::model::Decision;
use std::time::{Duration, Instant};

#[test]
#[ignore = "RED: runner option widening is exponential (40 options: 58s observed)"]
fn many_runner_options_stay_bounded_and_deny() {
    let cmd = format!("cat x.py | uv {} run python", vec!["-q"; 40].join(" "));
    let start = Instant::now();
    let v = detect("Bash", Some(&serde_json::json!({ "command": cmd })));
    let took = start.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "40 options before the sub-command took {took:?}"
    );
    assert!(matches!(v, Decision::Deny(_)), "{v:?}");
}
