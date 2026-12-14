//! `fde wait [TARGET] [--timeout SECS]` (fde-t14 R3): poll a target's
//! ratification status until it is ratified or the timeout passes. Read-only:
//! it only calls [`ratify::status`] and writes nothing.
//!
//! Exit: 0 ratified / 1 still unratified at the timeout / 2 undetermined
//! (unregistered, unreadable state, ...). Undetermined is never retried into a
//! 0 or 1: the first undetermined status ends the wait with 2.

use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use harness_core::verdict::Determination;

use crate::target::ResolvedTarget;
use crate::{ratify, EXIT_NEGATIVE, EXIT_UNDETERMINED};

/// Default `--timeout`, seconds.
pub const DEFAULT_TIMEOUT_SECS: u64 = 600;
/// Polling interval.
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// Wait for `t` to become ratified, for at most `timeout_secs`.
pub fn until_ratified(t: &ResolvedTarget, state: &Path, timeout_secs: u64) -> i32 {
    let started = Instant::now();
    let limit = Duration::from_secs(timeout_secs);
    loop {
        // An unregistered target reads as "unratified" in `ratify::status`, so
        // waiting on it would only time out; it can never become ratified here.
        if !ratify::is_registered_key(state, &t.state_key) {
            let _ = writeln!(
                std::io::stderr(),
                "fde wait: {} is not a registered target (run `fde begin` first)",
                t.root.display()
            );
            return EXIT_UNDETERMINED;
        }
        match ratify::status(t, state) {
            Determination::Known(ratify::Status::Ratified { .. }) => return 0,
            Determination::Known(ratify::Status::Unratified { .. }) => {}
            Determination::Undetermined(why) => {
                let _ = writeln!(
                    std::io::stderr(),
                    "fde wait: cannot determine the ratification status: {}",
                    why.as_str()
                );
                return EXIT_UNDETERMINED;
            }
        }
        let elapsed = started.elapsed();
        if elapsed >= limit {
            let _ = writeln!(
                std::io::stderr(),
                "fde wait: {} is still not ratified after {timeout_secs}s",
                t.root.display()
            );
            return EXIT_NEGATIVE;
        }
        std::thread::sleep(POLL_INTERVAL.min(limit - elapsed));
    }
}
