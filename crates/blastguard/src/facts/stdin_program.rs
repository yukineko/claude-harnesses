//! Stdin-program facts (mig-c6-stdin-program, catalog C6, spec §4).
//!
//! Types and vocabulary only. Extraction is done by the call sites (the stdin-exec scan
//! in `detect/payload.rs`, the fd tracker in `detect/payload/exec_fds.rs`, the `xargs`
//! shape in `detect/payload/stdin_program_shape.rs`, the upstream-stage and
//! function-shadow readers), which report the observed shape as a word plus the text
//! they observed. This module holds the facts and no conclusion (Deny / Ask); the
//! conclusion is `rules/stdin_program.toml`.

/// Words that appear in `classes`. One facts record carries exactly one word.
pub mod class {
    /// `xargs` input items ARE the program (`xargs -I{} sh -c '{}'`).
    pub const XARGS_PROGRAM_TEXT: &str = "xargs_program_text";
    /// `xargs` feeds a shell / interpreter a command built from unreadable input.
    pub const XARGS_UNREADABLE: &str = "xargs_unreadable";
    /// A procsub / fd program that could not be read (a program fed to an interpreter
    /// from an fd).
    pub const FD_PROGRAM_DENIED: &str = "fd_program_denied";
    /// Another reader's "cannot determine" sentence, relayed in `why`.
    pub const UNDETERMINED: &str = "undetermined";
    /// `. /dev/stdin` with an unmodelled `source` option.
    pub const SOURCE_OPTION: &str = "source_option";
    /// A shell fed a program on stdin with an unmodelled option.
    pub const SHELL_OPTION: &str = "shell_option";
    /// A code interpreter fed a program on stdin with an unmodelled option.
    pub const INTERPRETER_OPTION: &str = "interpreter_option";
    /// The upstream stage emits an unquoted shell expansion.
    pub const UNQUOTED_EXPANSION: &str = "unquoted_expansion";
    /// The upstream `printf` stage cannot be evaluated statically.
    pub const PRINTF_UNEVALUABLE: &str = "printf_unevaluable";
    /// The upstream stage is not a literal emitter (`echo` / `printf`).
    pub const NON_LITERAL_EMITTER: &str = "non_literal_emitter";
    /// A here-string operand that is a quoted / escaped word.
    pub const HERESTRING_QUOTED_OPERAND: &str = "herestring_quoted_operand";
    /// A here-string fed to a non-POSIX shell.
    pub const FOREIGN_SHELL: &str = "foreign_shell";
    /// A here-document body line mentions an fd an `exec` opened on literal text.
    pub const FD_HEREDOC_MENTION: &str = "fd_heredoc_mention";
    /// A read through an fd spelled with an expansion.
    pub const FD_DYNAMIC_SPELLING: &str = "fd_dynamic_spelling";
    /// An fd mention in a form the fd tracker does not read.
    pub const FD_UNREAD_FORM: &str = "fd_unread_form";
    /// An fd read in a shape the fd tracker does not follow.
    pub const FD_UNFOLLOWED_SHAPE: &str = "fd_unfollowed_shape";
    /// An fd read the fd tracker does not follow, with the reader's own sentence for why.
    pub const FD_UNFOLLOWED_RELAYED: &str = "fd_unfollowed_relayed";
    /// The upstream stage runs through an exec wrapper the line does not resolve.
    pub const UNRESOLVED_WRAPPER: &str = "unresolved_wrapper";
    /// `echo` / `printf` / `env` / `command` in the upstream stage may be a shell function.
    pub const SHADOWED_EMITTER: &str = "shadowed_emitter";
}

/// Facts of one stdin-program decision point. Every text slot is the call site's
/// observed text, empty when the class has none for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdinProgramFacts {
    /// The observed shape ([`class`]). Exactly one.
    pub classes: Vec<String>,
    /// The sentence naming the stage that takes its program from stdin (`{stdin.shape}`).
    pub shape: String,
    /// The stage / line text (`{stdin.stage}`).
    pub stage: String,
    /// The command an `xargs` hands its input items to (`{stdin.inner}`).
    pub inner: String,
    /// A sentence another reader built, relayed verbatim (`{stdin.why}`).
    pub why: String,
    /// The one observed word: an expansion, an operand, a shell or an emitter name
    /// (`{stdin.word}`).
    pub word: String,
    /// The fd number, as text (`{stdin.fd}`).
    pub fd: String,
}

impl StdinProgramFacts {
    /// Facts of `class` with every text slot empty.
    pub fn of(class: &str) -> Self {
        Self {
            classes: vec![class.to_string()],
            shape: String::new(),
            stage: String::new(),
            inner: String::new(),
            why: String::new(),
            word: String::new(),
            fd: String::new(),
        }
    }
}
