// Shared fixture for the stage-3 piece-6 tests.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports
)]
//! Transcript builders and state readers for the delegation-audit tests
//! (stage 3 piece 6 = A5, docs/DESIGN-fde-stage3-flow-integration.md).
//!
//! Written by an independent test author (CLAUDE.md section 2(a)). The
//! transcript shapes mirror `crates/autoflow/src/delegation_audit.rs`'s own
//! test helpers: an executed Bash call is an assistant line with a `tool_use`
//! block (`name == "Bash"`, `input.command`); its observed output is a user
//! line with a `tool_result` block.

use serde_json::{json, Value};

use crate::stage3_p5_support::Env;

/// The run id `Env::write_run_state` / `Env::pending` files under (file name
/// `run-20260101-000000-1.json`).
pub const RID: &str = "run-20260101-000000-1";

/// A run id shaped like a condukt run id but with no run file on disk.
pub const OTHER_RID: &str = "run-20260101-000000-9";

pub fn bash_line(command: &str) -> String {
    json!({
        "type": "assistant",
        "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": "toolu_test", "name": "Bash", "input": {"command": command}}
        ]}
    })
    .to_string()
}

pub fn result_line(text: &str) -> String {
    json!({
        "type": "user",
        "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_test", "content": text}
        ]}
    })
    .to_string()
}

pub fn prose_line(text: &str) -> String {
    Env::assistant_line(text)
}

/// The executed commands of a /flow-driven session that touched run `rid`.
pub fn flow_driven(rid: &str) -> Vec<String> {
    vec![
        bash_line("backlog lock acquire --task t1"),
        bash_line(&format!("condukt state resume-context --run {rid}")),
    ]
}

/// `delegation_audit_warned` of the persisted autoflow session state
/// (`None` when the file or the field is absent).
pub fn warned(env: &Env) -> Option<bool> {
    env.state_value()?
        .get("delegation_audit_warned")
        .and_then(Value::as_bool)
}

/// The advisory's own wording (autoflow `main.rs`), pinned by its command.
pub const ADVISORY_CMD: &str = "fugu-router record --class flow-delegation";
