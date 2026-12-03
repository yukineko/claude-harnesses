//! Facts about the write target of a `>` / `>>` / heredoc redirect (catalog C8,
//! mig-c8-redirect).
//!
//! Types only. The observation is made at the call sites in `detect.rs`
//! (`detect/redirect_call.rs`), with the segment's `Ctx` (place model, cwd,
//! recoverability probe, protected / system classifiers); the existing
//! classifiers' findings are carried as words. This module holds facts only: it
//! never says block or ask. The conclusion is `rules/redirect.toml`.

/// `op` words.
pub mod op {
    /// `>`, `>|`, `&>`, `N>`.
    pub const TRUNCATE: &str = "truncate";
    /// `>>`.
    pub const APPEND: &str = "append";
    /// A here-document body written to a file (no redirect operator of its own).
    pub const HEREDOC: &str = "heredoc";
}

/// `classes` words. One observation carries exactly one word.
pub mod class {
    /// The target lands in a system directory (a NEW file there is itself the change).
    pub const SYSTEM: &str = "system";
    /// The protected-path classifier observed a protected gate/config path, a
    /// workflow file, an unresolvable link, or a LaunchAgents new file.
    pub const PROTECTED: &str = "protected";
    /// The target names command-running configuration.
    pub const COMMAND_CONFIG: &str = "command_config";
    /// A truncating target that exists, or whose existence / recoverability
    /// cannot be determined, and no safer answer applies.
    pub const EXISTING: &str = "existing";
    /// A relative target after a `cd` / `pushd` / `popd` that cannot be resolved.
    pub const UNPLACEABLE: &str = "unplaceable";
    /// A glob target that cannot be placed.
    pub const GLOB_UNPLACED: &str = "glob_unplaced";
    /// A heredoc body written to a file an undetermined word of another command may name.
    pub const HEREDOC_UNDETERMINED: &str = "heredoc_undetermined";
    /// A truncating target inside this session's safe root (asked, not denied).
    pub const CONFINED: &str = "confined";
    /// The real landing of the target could not be determined.
    pub const LANDING_UNDETERMINED: &str = "landing_undetermined";
    /// A `>` inside the body of a quoted heredoc fed to a code interpreter whose target cannot be determined.
    pub const INTERPRETER_BODY: &str = "interpreter_body";
    /// The target only exists at run time (an unresolvable expansion).
    pub const RUNTIME_TARGET: &str = "runtime_target";
}

/// One observation about one redirect target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedirectFacts {
    /// An [`op`] word.
    pub op: String,
    /// [`class`] words (exactly one).
    pub classes: Vec<String>,
    /// The reason text naming the target and the finding; the rule's reason is `{redirect.detail}`.
    /// Carries `SYSTEM_HARM_MARK` for `system`.
    pub detail: String,
}
