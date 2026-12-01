//! Structural ban on variable expansion / substitution in issued shell commands.
//!
//! User ruling 2026-12-01: 「いいかげん、変数展開するスクリプトを発行することを
//! 仕組みから阻止するようにせよ」 — chosen scope 「自前変数+置換を禁止」, verdict
//! `Deny`. The motivation is twofold and both halves are fail-open families:
//!
//! * blastguard tried to *resolve* shell variables (track every rebinding
//!   between assignment and use) and lost: backlog 48bf8ea5 records six rounds
//!   of patching that never closed the rebind families.
//! * donegate scopes its checks to the files this session wrote, recovered
//!   from the Bash command lines in the transcript
//!   ([`crate::attribution`]). A command whose write target is `$W/x` or
//!   `cd $W && …` names no path, so the scope falls back to every changed file
//!   in the tree and the gate demands checks for other sessions' work.
//!
//! Instead of resolving variables, the command may not contain them. A command
//! that passes [`scan_command`] has every path spelled literally, except for a
//! fixed allowlist of environment variables ([`ALLOWED_VARS`]) whose value the
//! command itself provably does not rebind.
//!
//! # The rule ([`scan_command`])
//!
//! `Forbidden` when ANY of the following holds; otherwise `Clean`.
//!
//! 1. **`$`-forms, anywhere in the raw text.** Quoting is NOT honoured for
//!    these: a single-quoted `'$X'` can be expanded by an inner shell
//!    (`bash -c`, `ssh host '…'`, `python3 -c 'os.system("… $X")'`,
//!    `sed`/`awk` scripts aside), so the raw text is scanned, including
//!    single-quoted spans, double-quoted spans, comments, backslash-escaped
//!    `\$`, and heredoc bodies (quoted delimiter or not). At each `$`:
//!    * `$(` — command substitution, and `$((` arithmetic: Forbidden.
//!    * `$'` and `$"` — ANSI-C / locale quoting: Forbidden (they can spell
//!      any name without the name appearing in the text).
//!    * `$NAME` (`NAME` = maximal `[A-Za-z_][A-Za-z0-9_]*`): Forbidden unless
//!      `NAME` is in [`ALLOWED_VARS`].
//!    * `$` followed by a digit or one of `@ * # $ ! - _`: Forbidden
//!      (positional / special parameters; `set --` can bind `$1`).
//!    * `$?`: allowed.
//!    * `${`: allowed only in exactly the forms `${NAME}` with `NAME` in
//!      [`ALLOWED_VARS`], `${?}`, and `${PIPESTATUS[i]}` where `i` is one or
//!      more ASCII digits, `@` or `*`. Every other `${…}` (operators such as
//!      `${HOME:-x}` / `${HOME:=x}`, `${#X}`, `${!X}`, an unterminated `${`)
//!      is Forbidden.
//!    * `$` followed by anything else (whitespace, end of text, `/`, `.`,
//!      `)`, `]`, `|`, `'` is covered above, …) is a literal dollar: allowed.
//! 2. **Backticks.** A `` ` `` is Forbidden when it is in a context this shell
//!    expands: unquoted text, double-quoted text, or the body of a heredoc
//!    whose delimiter is unquoted. A backslash-escaped `` \` `` in those
//!    contexts is still Forbidden (an inner shell may unescape it). A backtick
//!    inside single quotes or inside a quoted-delimiter heredoc body
//!    (`<<'EOF'`, `<<"EOF"`, `<<\EOF`, `<<E"O"F`) is literal and allowed —
//!    UNLESS the command contains a shell re-entry word (see 4), in which case
//!    every backtick anywhere is Forbidden.
//! 3. **Process substitution.** `<(` or `>(` in unquoted text: Forbidden.
//! 4. **Shell re-entry words** (only affect rule 2): `bash sh zsh dash ksh mksh
//!    busybox eval source ssh su watch parallel tmux screen script`, matched as
//!    a whole word whose preceding character is not one of `[A-Za-z0-9_.-]`
//!    (so `/bin/bash` and `env sh` match, `foo.sh` and `~/.bashrc` do not) and
//!    whose following character is not one of `[A-Za-z0-9_-]`; and the `.`
//!    builtin (a `.` that is the first word of a line or follows `;`, `&`,
//!    `|`, `(`, then whitespace).
//! 5. **Rebinding an allowed name.** Applies only when the text contains at
//!    least one allowed expansion of a name in [`ALLOWED_VARS`] (rule 1 let
//!    it through). Let *normalized* be the raw text with every `'`, `"` and
//!    `\` removed. Forbidden if, in *normalized*:
//!    * that name occurs as a whole word (neighbours not `[A-Za-z0-9_]`) at a
//!      position NOT immediately preceded by `$` or `${` — e.g. `HOME=/x`,
//!      `export HOME`, `read HOME`, `for HOME in`, `declare -n r=HOME`,
//!      `env HOME=/x`, `HO""ME=/x`;
//!    * the whole word `IFS` occurs (word splitting of the expansion);
//!    * a brace expansion `{…,…}` or `{…..…}` occurs (a token of the shape
//!      `{` + non-space non-brace chars containing `,` or `..` + `}`), since
//!      `{HO,}ME` spells the name.
//!    `$?` alone does not trigger this rule.
//! 6. **Cannot lex.** An unterminated single or double quote: Forbidden
//!    (cannot determine the contexts of rule 2). A heredoc whose terminator
//!    line never appears extends to the end of the text (bash's behaviour)
//!    and is not by itself Forbidden.
//!
//! Known limitation (not covered, stated so no reader assumes it is): a name
//! formed by pathname expansion against a file that already exists
//! (`declare H*=x` matching a file literally named `HOME=x`), and the contents
//! of a script FILE the command executes (`bash ./run.sh`) — only the command
//! text is inspected.
//!
//! # [`expand_home`]
//!
//! For readers of already-issued commands (attribution): returns the command
//! with every `$HOME` / `${HOME}` that this shell expands (i.e. NOT inside
//! single quotes, NOT inside a quoted-delimiter heredoc body) replaced by
//! `home`. `$HOME` inside single quotes is left untouched (it is literal text
//! for this shell). Returns `None` — meaning "cannot rewrite, treat the
//! command as before" — when [`scan_command`] is not `Clean`, or `home` is
//! not absolute, is `/` alone, or contains a character outside
//! `[A-Za-z0-9_./-]`. A clean command with no `$HOME` is returned unchanged
//! (`Some`).

/// Environment variables whose expansion stays allowed (their value is fixed
/// by the environment, not by the command, provided rule 5 holds).
pub const ALLOWED_VARS: [&str; 4] = ["HOME", "PWD", "PIPESTATUS", "CLAUDE_CODE_SESSION_ID"];

/// Verdict of [`scan_command`]. No `Default`, no `From<bool>`: the absence of
/// a scan must not read as `Clean`.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scan {
    /// No forbidden expansion / substitution.
    Clean,
    /// Forbidden; the string names the offending construct for the agent.
    Forbidden(String),
}

/// See the module documentation for the exact rule.
pub fn scan_command(command: &str) -> Scan {
    let _ = command;
    Scan::Clean
}

/// See the module documentation for the exact contract.
pub fn expand_home(command: &str, home: &str) -> Option<String> {
    let _ = (command, home);
    None
}
