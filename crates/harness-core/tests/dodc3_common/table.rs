//! In-scope / excluded hook tables for DoD-C3 R3 (spec harness-dodc3).
//!
//! Test-owned oracle, classified by the test author from the callers in
//! crates/*/src (run_guarded / run_pretooluse_guarded / run_posttooluse_guarded
//! = verdict) and the spec text. Rows marked "judgement" in the exclusion
//! reason are an UNVERIFIED classification (CLAUDE.md s2): a different agent
//! that disagrees must say so in review rather than editing this table to turn
//! a test green.
//!
//! Entry = (crate dir, binary, subcommand).

pub type Entry = (&'static str, &'static str, &'static str);

/// (a) verdict hooks that hooks.json registers by default.
pub const IN_SCOPE_A: &[Entry] = &[
    ("answerlang", "answerlang", "ask"),
    ("answerlang", "answerlang", "stop"),
    ("askroute", "askroute", "stop"),
    ("blastguard", "blastguard", ""),
    ("budgetguard", "budgetguard", "gate"),
    ("condukt", "condukt", "editgate"),
    ("condukt", "condukt", "testscope"),
    ("context-governor", "context-governor", ""),
    ("ctxrot", "ctxrot", "preguard"),
    ("fde", "fde", "gate"),
    ("fde", "fde", "prompt-submit"),
    ("fde", "fde", "stop-gate"),
    ("memgate", "memgate", "gate"),
    ("modelguard", "modelguard", "gate"),
    ("onepass", "onepass", "gate"),
    ("parallelguard", "parallelguard", "boundary"),
    ("parallelguard", "parallelguard", "gate"),
    ("precommit-audit", "precommit-audit", "--mode stop"),
    ("reviewgate", "reviewgate", "review"),
    ("session-master", "session-master", "gate"),
    ("webqa", "webqa", "gate"),
];

/// (b) verdict hooks that are NOT registered by default (installed by hand).
/// (entry, reason)
pub const IN_SCOPE_B: &[(Entry, &str)] = &[
    (
        ("propguard", "propguard", "stop"),
        "propguard/hooks/hooks.json is `{ \"hooks\": {} }`; plugin.json says the Stop hook is not wired by default, but main.rs runs it under run_guarded",
    ),
    (
        ("flow", "flow", "stop-gate"),
        "flow/hooks/hooks.json is `{ \"hooks\": {} }` since stage-3 piece 14 (the Stop gate moved to fde stop-gate P-driver); the flow binary keeps an unwired stop-gate subcommand that still runs under run_guarded",
    ),
    (
        ("sitecraft", "sitecraft", "gate"),
        "sitecraft/hooks/hooks.json is `{ \"hooks\": {} }` since the stage-2 demotion (plugin deprecated in favour of `webqa check pages|security` and fde); the sitecraft binary keeps an unwired gate subcommand that still runs under run_guarded",
    ),
];

/// Observability / injection hooks with no allow/deny decision of their own.
pub const EXCLUDE_REASON: &str =
    "judgement (unverified): observability / context-injection / bookkeeping hook; no allow-deny-block decision (run_hook or run_hook_named, or no verdict output)";

pub const EXCLUDED: &[Entry] = &[
    ("answerlang", "answerlang", "prompt"),
    ("answerlang", "answerlang", "session-start"),
    ("backlog", "backlog", "session-start"),
    ("beacon", "beacon", "notify"),
    ("blastguard", "blastguard", "record-approval"),
    ("cmdstyle", "cmdstyle", "pre-tool-use"),
    ("cmdstyle", "cmdstyle", "session-start"),
    ("cmdstyle", "cmdstyle", "subagent-start"),
    ("compass", "compass", "breadcrumb"),
    ("compass", "compass", "nudge"),
    ("condukt", "condukt", "restore"),
    ("condukt", "condukt", "session-heartbeat"),
    ("condukt", "condukt", "state record-run --all --stop-hook"),
    ("condukt", "condukt", "subagent-stop"),
    ("condukt", "condukt", "testscope-confirm"),
    ("ctxrot", "ctxrot", "guard"),
    ("ctxrot", "ctxrot", "handoff"),
    ("ctxrot", "ctxrot", "handoff-record"),
    ("ctxrot", "ctxrot", "rescue"),
    ("ctxrot", "ctxrot", "restore"),
    ("ctxrot", "ctxrot", "toolguard"),
    ("daily", "daily", "session-start"),
    ("difflog", "difflog", "session-end"),
    ("difflog", "difflog", "session-start"),
    ("fde", "fde", "ask-record"),
    ("fde", "fde", "pre-compact"),
    ("fetchguard", "fetchguard", "scan"),
    ("fugu-router", "fugu-router", "agent-model"),
    ("fugu-router", "fugu-router", "agent-record"),
    ("fugu-router", "fugu-router", "prompt"),
    ("fugu-router", "fugu-router", "session-end-sync"),
    ("gauge", "gauge", "record"),
    ("harness-status", "harness-status", "session-start"),
    ("hostaudit", "hostaudit", "session-start"),
    ("hypothesis", "hypothesis", "session-start"),
    ("interventions", "interventions", "hook post-tool-use"),
    ("interventions", "interventions", "hook user-prompt-submit"),
    ("onepass", "onepass", "reset"),
    (
        "overwatch",
        "overwatch",
        "ask-learn --hook --budget-secs 15",
    ),
    ("overwatch", "overwatch", "presence"),
    ("overwatch", "overwatch", "status"),
    ("parallelguard", "parallelguard", "post"),
    ("parallelguard", "parallelguard", "subagent-stop"),
    ("playbook", "playbook", "inject"),
    ("runbook", "runbook", "inject"),
    ("session-insights", "session-insights", "record"),
    ("session-insights", "session-insights", "sessionend"),
    ("session-insights", "session-insights", "stop"),
    ("session-master", "session-master", "hook drain"),
    ("session-master", "session-master", "hook prompt"),
    ("session-master", "session-master", "hook session-end"),
    ("session-master", "session-master", "hook session-start"),
    ("session-master", "session-master", "hook stop"),
    ("ship", "ship", "session-end"),
    ("specguard", "specguard", "pending"),
    ("stuckguard", "stuckguard", "watch"),
];
