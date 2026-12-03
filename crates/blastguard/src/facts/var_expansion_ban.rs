//! Variable-expansion ban facts (mig-c3-var-expansion-ban, catalog C3, spec §4).
//!
//! Types and vocabulary only. The observation is made by
//! [`harness_core::shellexp::scan_command`] (user ruling 2026-12-01) and handed
//! over by the hook layer (`main.rs`, `varexp_overlay`). This module holds the
//! facts and no conclusion (Deny / Ask); the conclusion is
//! `rules/var_expansion_ban.toml`.

/// Words that appear in `classes`. One facts record carries exactly one word.
pub mod class {
    /// `scan_command` found the Bash command `Forbidden`.
    pub const FORBIDDEN: &str = "forbidden";
}

/// The facts of one variable-expansion decision point.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VarExpansionBanFacts {
    /// The observed shape (exactly one word of [`class`]).
    pub classes: Vec<String>,
    /// `scan_command`'s reason for the `Forbidden` verdict, inserted verbatim
    /// into `{varexp.detail}`.
    pub detail: String,
}
