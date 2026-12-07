//! Facts about an analysis limit (catalog C12 AnalysisLimit, mig-c12-analysis-limit).
//!
//! Types only. The observation is made at the call sites in `detect.rs`,
//! `detect/command_at.rs`, `detect/readings.rs`, `detect/budget.rs`,
//! `detect/cwd.rs` and `detect/brace_words.rs`: blastguard could not finish, or
//! could not trust, its analysis of the text. The call site records WHICH limit
//! was hit (one `classes` word) and the words the reason names; this module
//! holds facts only and never says block or ask. The conclusion, and the reason
//! text, is `rules/analysis_limit.toml`.

/// `classes` words. One observation carries exactly one word.
pub mod class {
    /// The command executed comes from a value that only exists at run time.
    pub const COMMAND_WORD_UNRESOLVABLE: &str = "command_word_unresolvable";
    /// A loop variable takes more combinations than are evaluated.
    pub const LOOP_VARIANTS_TOO_MANY: &str = "loop_variants_too_many";
    /// An earlier `cd`/`pushd` moved the directory and the rewrite was lost.
    pub const CD_REWRITE_LOST: &str = "cd_rewrite_lost";
    /// The command word is an expansion.
    pub const COMMAND_WORD_EXPANSION: &str = "command_word_expansion";
    /// Unknown head whose tail parses as a destructive command line.
    pub const UNKNOWN_HEAD_DESTRUCTIVE_TAIL: &str = "unknown_head_destructive_tail";
    /// Unknown head whose tail is itself unknown.
    pub const UNKNOWN_HEAD_UNKNOWN_TAIL: &str = "unknown_head_unknown_tail";
    /// The `eval` / `-c` text lost its line breaks.
    pub const EVAL_LINE_BREAKS_LOST: &str = "eval_line_breaks_lost";
    /// An unknown wrapper's tail could not be read with its line breaks intact
    /// (`head` names the wrapper's command word).
    pub const UNKNOWN_WRAPPER_TAIL_LINE_BREAKS_LOST: &str = "unknown_wrapper_tail_line_breaks_lost";
    /// A non-POSIX shell language.
    pub const NON_POSIX_SHELL: &str = "non_posix_shell";
    /// The per-command analysis budget is spent.
    pub const TOO_COMPLEX: &str = "too_complex";
    /// The budget is spent at a position that may reach a system directory.
    pub const TOO_COMPLEX_SYSTEM_HARM: &str = "too_complex_system_harm";
    /// The shell/wrapper nesting depth limit.
    pub const DEPTH_EXHAUSTED: &str = "depth_exhausted";
    /// A quoted / escaped operand after a `cd`.
    pub const CWD_QUOTED_OPERAND: &str = "cwd_quoted_operand";
    /// A relative operand after a `cd`/`pushd` whose target is unresolved.
    pub const CWD_UNKNOWN_RELATIVE: &str = "cwd_unknown_relative";
    /// An unquoted here-document body whose expansion is undetermined.
    pub const HEREDOC_EXPANSION_UNDETERMINED: &str = "heredoc_expansion_undetermined";
    /// A line continuation whose reading is undetermined.
    pub const LINE_CONTINUATION_UNDETERMINED: &str = "line_continuation_undetermined";
    /// A shell function call whose body is undetermined.
    pub const FUNCTION_CALL_UNDETERMINED: &str = "function_call_undetermined";
    /// A bash 3.2 here-document inside `$(...)`.
    pub const BASH32_HEREDOC_SUBST: &str = "bash32_heredoc_subst";
    /// An earlier statement of the line changes git's config.
    pub const GIT_CONFIG_ALIAS: &str = "git_config_alias";
    /// A brace expansion past the enumeration bound.
    pub const BRACE_EXPANSION_TOO_MANY: &str = "brace_expansion_too_many";
    /// An unquoted brace expansion (`{a,b}`, `{1..3}`): refused, user ruling 2026-12-08.
    pub const BRACE_EXPANSION: &str = "brace_expansion";
    /// A `.` / `source` runs text this line wrote, or feeds it content that
    /// cannot be read statically (ruling 2026-12-05; `operand` names it).
    pub const SOURCE_UNKNOWN_CONTENT: &str = "source_unknown_content";
}

/// One observation of an analysis limit.
#[derive(Debug, Clone, Default)]
pub struct AnalysisLimitFacts {
    pub classes: Vec<String>,
    pub word: String,
    pub name: String,
    pub count: String,
    pub limit: String,
    pub head: String,
    pub program: String,
    pub cmd: String,
    pub detail: String,
    pub operand: String,
    pub sub: String,
    pub config: String,
}

impl AnalysisLimitFacts {
    /// A record of exactly one class word.
    pub fn new(class: &str) -> Self {
        AnalysisLimitFacts {
            classes: vec![class.to_string()],
            ..Default::default()
        }
    }
}
