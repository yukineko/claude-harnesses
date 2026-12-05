//! Facts of family C7 Interpreter (python / perl / node code analysis, osascript):
//! what the analysers under `detect/interpreter/` observed at a decision point.
//! This module only holds the observation; `rules/interpreter.toml` decides what
//! it means (`tool = "interpreter"`, class key `interp.classes`).
//!
//! Placeholders a rule's reason may use (all inserted verbatim, in one pass):
//! `{interp.detail}` (an INNER reason built by another reader, relayed as is),
//! `{interp.line}` (the shell line / argv a call hands over), `{interp.call}`
//! (the call name), `{interp.path}` (the system path), `{interp.shape}` (the
//! leading "`python3` is invoked with ..." clause), `{interp.app}` /
//! `{interp.what}` (osascript target and action), `{interp.shown}` /
//! `{interp.candidate}` / `{interp.holes}` / `{interp.why}` (a literal with
//! undecoded escapes: its spelling, one reading of it, the hole count, why a
//! reading could not be resolved). Part B (the core `detect/interpreter.rs`)
//! adds `{interp.head}` (the interpreter word), `{interp.operand}` (the
//! protected operand / glob / written candidate) and `{interp.redirect}` (the
//! first undetermined `>` row); `{interp.detail}` there may carry a leading
//! `"<inner reason>; "` that the rule's own text continues. The rest of
//! part C adds `{interp.root}` (the iterated root a path below it is built from).

/// The observed shape, one word per record (the `interp.classes` key).
pub mod class {
    pub const SYSTEM_PATH_CALL: &str = "system-path-call";
    pub const OSASCRIPT_REMOVAL: &str = "osascript-removal";
    pub const OSASCRIPT_UNRESOLVED_TARGET: &str = "osascript-unresolved-target";
    pub const LITERAL_SYSTEM_TARGET: &str = "literal-system-target";
    pub const SHELL_LINE_RELAYED: &str = "shell-line-relayed";
    pub const ARGV_RELAYED: &str = "argv-relayed";
    pub const LINE_BREAKS_LOST: &str = "line-breaks-lost";
    /// A Perl program that runs a shell string through `readpipe`, which no
    /// literal scan reaches (`q(…)`, concatenation): the string is unjudged.
    pub const PERL_READPIPE_UNJUDGED: &str = "perl-readpipe-unjudged";
    /// A Perl program that runs code or a shell string (`qx`, `system`, `exec`,
    /// `eval`, `do`, backticks) blastguard does not evaluate.
    pub const PERL_EXEC_UNJUDGED: &str = "perl-exec-unjudged";
    pub const PYTHON_UNTOKENISABLE: &str = "python-untokenisable";
    /// A Python program fed on stdin: no stand-in line can replace its body.
    pub const PYTHON_STDIN_BODY_NO_STAND_IN: &str = "python-stdin-body-no-stand-in";
    pub const LITERAL_UNDECODABLE: &str = "literal-undecodable";
    pub const LITERAL_TOO_MANY_HOLES: &str = "literal-too-many-holes";
    pub const LITERAL_HOLE_IN_DIRECTORY: &str = "literal-hole-in-directory";
    pub const LITERAL_UNRESOLVED_SYMLINK: &str = "literal-unresolved-symlink";
    pub const PYTHON_PATH_UNRESOLVED: &str = "python-path-unresolved";
    pub const PYTHON_CALL_RELAYED: &str = "python-call-relayed";
    pub const PYTHON_FILE_RELAYED: &str = "python-file-relayed";
    pub const PYTHON_COMPUTED_COMMAND: &str = "python-computed-command";
    pub const PYTHON_CODE_BUILDING: &str = "python-code-building";
    pub const PYTHON_ESCAPED_RUNNER: &str = "python-escaped-runner";
    pub const PYTHON_CALL_PATH_UNRESOLVED: &str = "python-call-path-unresolved";
    pub const PYTHON_CALL_COMPUTED: &str = "python-call-computed";
    pub const PYTHON_SQL_COMPUTED: &str = "python-sql-computed";
    pub const PYTHON_SQL_DESTRUCTIVE: &str = "python-sql-destructive";
    pub const PYTHON_IMPORT_RELATIVE: &str = "python-import-relative";
    pub const PYTHON_IMPORT_STAR: &str = "python-import-star";
    pub const PYTHON_IMPORT_FOREIGN: &str = "python-import-foreign";
    // Part B: the core decision sites.
    pub const DESTRUCTIVE_CALL: &str = "destructive-call";
    pub const DESTRUCTIVE_STRING_CALL: &str = "destructive-string-call";
    pub const STDIN_PROGRAM_DENIED: &str = "stdin-program-denied";
    pub const PROTECTED_OPERAND: &str = "protected-operand";
    pub const PROTECTED_GLOB_PREFIX: &str = "protected-glob-prefix";
    pub const PROTECTED_GLOB_OPAQUE: &str = "protected-glob-opaque";
    pub const REDIRECT_UNDETERMINED: &str = "redirect-undetermined";
    pub const REDIRECT_UNDETERMINED_MARKED: &str = "redirect-undetermined-marked";
    pub const INERT_LITERAL: &str = "inert-literal";
    pub const INERT_LITERAL_MARKED: &str = "inert-literal-marked";
    pub const COMMENT_MENTION: &str = "comment-mention";
    pub const COMMENT_MENTION_MARKED: &str = "comment-mention-marked";
    pub const EXPANSION_TEMPLATE: &str = "expansion-template";
    pub const PROGRAM_RELAYED: &str = "program-relayed";
    pub const NAMES_PROTECTED_PATH: &str = "names-protected-path";
    pub const WRITE_UNRECOVERABLE: &str = "write-unrecoverable";
    pub const WRITE_PROBE_UNDETERMINED: &str = "write-probe-undetermined";
    pub const WRITE_UNRESOLVED_SYMLINK: &str = "write-unresolved-symlink";
    pub const PROGRAM_NOT_ON_COMMAND_LINE: &str = "program-not-on-command-line";
    pub const CODE_BUILDING_MARKER: &str = "code-building-marker";
    pub const COMPUTED_SHELL_SCRIPT: &str = "computed-shell-script";
    // The rest: python_semantics `under_verdict` / `escaped`.
    pub const UNDER_PATH_UNRESOLVED: &str = "under-path-unresolved";
    pub const UNDER_TREE_TOP_HIDDEN: &str = "under-tree-top-hidden";
    pub const UNDER_PROTECTED_ROOT: &str = "under-protected-root";
    pub const UNDER_INNER_RELAYED: &str = "under-inner-relayed";
    pub const PATH_REF_ESCAPED: &str = "path-ref-escaped";
}

/// One observation at an interpreter decision point.
#[derive(Debug, Clone, Default)]
pub struct InterpreterFacts {
    pub classes: Vec<String>,
    pub detail: String,
    pub line: String,
    pub call: String,
    pub path: String,
    pub shape: String,
    pub app: String,
    pub what: String,
    pub shown: String,
    pub candidate: String,
    pub holes: String,
    pub why: String,
    pub head: String,
    pub root: String,
    pub operand: String,
    pub redirect: String,
}

impl InterpreterFacts {
    /// A record of exactly one class word.
    pub fn new(class: &str) -> Self {
        InterpreterFacts {
            classes: vec![class.to_string()],
            ..Default::default()
        }
    }
}
