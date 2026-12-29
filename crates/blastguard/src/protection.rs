//! blastguard's protection statement (backlog 3a8e3b73): what this gate
//! protects, from what, and on what grounds. Printed verbatim by
//! `blastguard --protects`, and read out of this file by
//! `scripts/check-gate-protection.py`, which requires every field non-empty.
//!
//! Keep each field one ordinary string literal (`\` line continuations are
//! fine): the checker parses the literal without building the crate and
//! reports anything else as undetermined.

use harness_core::gate::Protection;

pub const PROTECTION: Protection = Protection {
    protects: "The model's command discipline in the main checkout: Bash \
        commands there stay short and simple (cmdstyle C1-C4), so that a \
        human and the other gates can read what is being run. Only the Bash \
        tool is judged. Nothing is judged in a linked git worktree or a temp \
        directory ($TMPDIR, /tmp, /private/tmp, /var/folders). It protects \
        no file, path or system state directly (user ruling \
        blastguard-cmdstyle-only-20261229).",
    against: "A Bash command outside a linked worktree and temp that breaks \
        cmdstyle: over 500 characters (C1), more than 8 simple commands (C2), \
        eval / alias / function definitions / brace expansion / unquoted \
        globs / process substitution / arrays / zsh-only syntax / a pipe to a \
        shell / a variable as the command name (C3), or an over-long heredoc \
        or python3 -c style body (C4). Such a command is denied. A command \
        that cannot be parsed is denied (cannot determine resolves to the \
        restrictive side), and a panic anywhere on the verdict path exits 2, \
        which blocks the call.",
    grounds: "docs/specs/blastguard-cmdstyle.md (R1-R5, C1-C4) and the user \
        ruling blastguard-cmdstyle-only-20261229. The refuse-when-undetermined \
        half is checked by crates/blastguard/src/cmdstyle.rs (unreadable input \
        and unparseable commands return a deny) and by \
        tests/cmdstyle_panic_blocks_20261229.rs (an injected panic exits 2). \
        What it does not protect is stated in the spec: a conforming command \
        is allowed whatever it does.",
};
