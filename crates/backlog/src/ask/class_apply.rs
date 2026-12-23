//! R9 (docs/specs/remote-coordination.md §13): asks of the other human-Ask
//! classes (ratification, push grant, forget, handover) carry a class marker
//! in their question. Their local effect is fde's, not backlog's: before the
//! ask is marked answered, `fde remote-apply` runs and must exit 0.
//!
//! The marker prefixes are the grammar `fde ask-record` reads
//! (`crates/fde/src/ask.rs`, `crates/fde/src/owner.rs`). backlog does not link
//! fde, so only the prefixes are mirrored here; fde parses the full marker and
//! refuses a malformed one. Matching the prefix alone is deliberately wider
//! than fde's grammar: a question that merely mentions a prefix is treated as
//! a class ask, fde refuses it, and the ask stays open (the restrictive side).

use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{bail, Context, Result};

const CLASS_PREFIXES: [&str; 4] = [
    "[fde-ratify ",
    "[push-grant ",
    "[fde-forget ",
    "[fde-handover ",
];

/// Whether `question` carries a class marker prefix.
pub(crate) fn is_class_ask(question: &str) -> bool {
    CLASS_PREFIXES.iter().any(|p| question.contains(p))
}

/// Run `fde remote-apply --ask-id <id> --answer-file <file>`; Ok only on exit 0.
/// A missing or unspawnable `fde`, a signal, or any non-zero exit refuses.
pub(crate) fn run_fde_remote_apply(ask_id: &str, answer_file: &Path) -> Result<()> {
    let out = Command::new("fde")
        .arg("remote-apply")
        .arg("--ask-id")
        .arg(ask_id)
        .arg("--answer-file")
        .arg(answer_file)
        .stdin(Stdio::null())
        .output()
        .context(
            "this ask is of a class that `fde remote-apply` applies, and `fde` cannot be run",
        )?;
    if out.status.success() {
        return Ok(());
    }
    // fde's own stderr is not echoed: a stale `fde` on PATH answers with a
    // usage error, which must not read as a verdict. Re-run
    // `fde remote-apply` by hand to see the reason.
    bail!("`fde remote-apply` refused ({})", out.status)
}
