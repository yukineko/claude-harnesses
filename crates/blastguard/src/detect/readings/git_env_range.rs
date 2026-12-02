//! Range-Deny rows for the git environment / git config of a command line
//! (backlog 5ab1661f, user ruling 2026-11-30: "when an area keeps yielding
//! holes, range-Deny the whole range as ONE row").
//!
//! Since git-env-range-migrate (user ruling 2026-12-02, "judgement is all
//! rules, analysis is the lib") this module only wires the analysis together:
//!
//! * the reading of the line (which statements assign which git environment
//!   names, which sourced files do, which `git config` writes a later `git`
//!   reads) lives in [`crate::facts::git_env_range`];
//! * the verdict (a Deny and its reason) lives in `rules/git_env_range.toml`
//!   and comes back through [`crate::ruleengine::judge_git_env_range`];
//! * the static-path probe (`NAME=<static path> git rm …` run through the whole
//!   judge) is analysis and stays here: the caller hands the judge in as a
//!   closure that reports the reason when the probe is blocked, and
//!   [`IN_PROBE`] keeps the probe from re-entering this row.
//!
//! The row is raise-only: it returns a Deny or nothing, never an Allow.

use std::cell::Cell;

use crate::model::Decision;
use crate::scope::SafeRoots;

thread_local! {
    /// Set while the row analyses its synthetic `NAME=V git rm …` line, so the
    /// row does not re-enter itself on the probe.
    static IN_PROBE: Cell<bool> = const { Cell::new(false) };
}

/// The GIT-ENV and GIT-CONFIG rows over `text` (the line after static
/// bindings were resolved). `probe` analyses a command line like the hook does
/// and returns the reason when that analysis blocks it.
pub(super) fn range_deny(
    text: &str,
    scope: &SafeRoots,
    probe: &dyn Fn(&str) -> Option<String>,
) -> Option<Decision> {
    if IN_PROBE.with(Cell::get) {
        return None;
    }
    let guarded = |line: &str| {
        let was = IN_PROBE.with(|p| p.replace(true));
        let reason = probe(line);
        IN_PROBE.with(|p| p.set(was));
        reason
    };
    let facts = crate::facts::git_env_range::extract(text, scope.home_real(), &guarded)?;
    let (decision, rule_id) = crate::ruleengine::judge_git_env_range(&facts);
    crate::detect::tee::record_callsite_outcome(&decision, rule_id.as_deref());
    Some(decision)
}
