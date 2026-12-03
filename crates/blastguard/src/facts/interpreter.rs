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
//! reading could not be resolved).

/// The observed shape, one word per record (the `interp.classes` key).
pub mod class {
    pub const SYSTEM_PATH_CALL: &str = "system-path-call";
    pub const OSASCRIPT_REMOVAL: &str = "osascript-removal";
    pub const OSASCRIPT_UNRESOLVED_TARGET: &str = "osascript-unresolved-target";
    pub const LITERAL_SYSTEM_TARGET: &str = "literal-system-target";
    pub const SHELL_LINE_RELAYED: &str = "shell-line-relayed";
    pub const ARGV_RELAYED: &str = "argv-relayed";
    pub const LINE_BREAKS_LOST: &str = "line-breaks-lost";
    pub const PYTHON_UNTOKENISABLE: &str = "python-untokenisable";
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
