//! parallelguard's protection statement (backlog 3a8e3b73): what this gate
//! protects, from what, and on what grounds. Printed verbatim by
//! `parallelguard --protects`, and read out of this file by
//! `scripts/check-gate-protection.py`, which requires every field non-empty.
//!
//! Keep each field one ordinary string literal (`\` line continuations are
//! fine): the checker parses the literal without building the crate and
//! reports anything else as undetermined. `grounds` must cite something that
//! can be checked — code or a measured incident — never a promise.
//!
//! parallelguard's enablement is parked by user ruling
//! (`scripts/parked-plugins.json`). The statement must say so: describing the
//! cap without that would read as if it were being enforced.

use harness_core::gate::Protection;

pub const PROTECTION: Protection = Protection {
    protects: "NOT ACTIVE until the plugin is enabled: enablement parked by user ruling \
        2026-08-28 (scripts/parked-plugins.json); while parked none of its hooks fire and \
        nothing is gated. When enabled, it protects the host machine's responsiveness from \
        overload: every tool call is held back while the machine is overloaded (any PSI some \
        avg10 >= 60.0 or MemAvailable < 1048576 KiB), and Task/Agent subagent launches share \
        one machine-wide ledger whose size comes from the measured load \
        (src/load.rs admission_limit). Bash calls are not counted.",
    against: "A machine driven into overload - a fan-out of subagents across sessions, or \
        any tool call issued while PSI or memory is already past the limit. When enabled, \
        its PreToolUse hook on every tool (hooks/hooks.json, `parallelguard gate`) waits up \
        to PARALLELGUARD_WAIT_BUDGET_MS (default 5000 ms) for headroom and otherwise denies \
        with a message asking to retry (src/tool_gate.rs wait_for_headroom); it also denies \
        when the load cannot be measured, the payload cannot be parsed, the ledger cannot be \
        locked, read or written, a panic occurs (src/main.rs cmd_gate), or the platform \
        binary is missing (bin/parallelguard launcher). PostToolUse(Agent|Task), SubagentStop \
        and the turn-boundary hooks only release or reclaim slots; a background subagent \
        keeps its slot until SubagentStop, a dead owner or the 6 h TTL.",
    grounds: "Rationale, not a recorded incident: user ruling 2026-12-10 \
        (parallelguard-load-redesign) replaced the per-session Bash/subagent count with \
        a load-based gate. Deny-when-undetermined is grounded in src/main.rs cmd_gate and \
        src/tool_gate.rs overload_reason: a PreToolUse hook that exits 0 with no output, or \
        panics (exit 101, a non-blocking hook error), is an allow, so an unmeasurable load \
        is treated as overload.",
};
