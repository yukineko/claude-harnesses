//! Known-inert statements: the ONE structural order rule for "does a binding
//! the line made earlier still hold at this later reference?" (backlog
//! 48bf8ea5; replaces the per-family blocklist patches of six earlier rounds).
//!
//! A variable binding is believed only while EVERY statement between the
//! binding and the use is POSITIVELY known not to bind a variable and not to
//! run a hook. "Positively known" means: the statement is made of structural
//! punctuation / keywords only, or its command word is a literal that is in
//! the data tables below ([`INERT_EXTERNALS`], [`inert_builtin_ok`]) and its
//! arguments carry nothing that executes in the parent shell. Anything else
//! (an unknown head, `eval`, `read`, `let`, `shift X`, `printf '%d' X`,
//! `a[X]=1`, `repeat`, `select`, a call of a function the line defines, ...)
//! is NOT known inert, so the binding is dropped and a write position that
//! needed it is Undetermined (Deny / Ask, never Allow): an unlisted command
//! costs a resolution, never a verdict.
//!
//! The tables are data. Adding a head to them is a claim that the head cannot
//! bind a shell variable (bash and zsh), change an option or run a hook, and
//! needs a test that says so.

use super::ast::{Value, Word};
use super::vars::{
    defines_shell_function, is_shell_identifier, quote_aware_words, segment_arithmetic_may_assign,
    shell_modes, unquote_literal_value, word_binds_name,
};
use super::{is_assignment, normalized_command};

/// External programs (never a shell builtin, in bash or zsh) that cannot bind
/// a variable of the calling shell. Only consulted for a bare name, and only
/// when the line defines no function of that name.
const INERT_EXTERNALS: &[&str] = &[
    "awk", "basename", "bash", "bat", "cargo", "cat", "chmod", "chown", "clang", "cmp", "cp",
    "curl", "cut", "date", "dd", "df", "diff", "dirname", "docker", "du", "env", "fd", "file",
    "find", "gcc", "git", "go", "grep", "gzip", "head", "jq", "ln", "ls", "make", "mkdir",
    "mktemp", "mv", "node", "npm", "perl", "pnpm", "python", "python3", "readlink", "realpath",
    "rg", "rm", "rmdir", "rustc", "rustfmt", "sed", "seq", "sh", "sleep", "sort", "stat", "tail",
    "tar", "tee", "touch", "tr", "uniq", "unzip", "wc", "wget", "xargs", "yarn", "zip", "zsh",
];

/// Leading tokens that only structure the statement and run nothing
/// themselves; what follows them is judged.
const STRUCTURE_WORDS: &[&str] = &[
    "{", "}", "(", ")", "!", "then", "else", "do", "done", "fi", "esac", ";;", "if", "elif",
    "while", "until",
];

/// What this line's own text fixes about hooks, computed once per line.
pub(super) struct InertCtx {
    /// Names of functions the line defines (a call may run any body).
    functions: Vec<String>,
    /// No alias / trap / hook on the line may bind a name
    /// ([`shell_modes`]): only then are `alias` / `trap` / `unalias`
    /// statements inert themselves (their bodies were judged by the same
    /// mode computation and set the flag when they could bind).
    hooks_inert: bool,
    /// Some name on the line may have the integer / float attribute
    /// (`integer`, `float`, `declare|typeset|local -i|-F|-E`): assigning it
    /// evaluates the value as arithmetic.
    numeric_attr: bool,
    /// Another statement of the line assigns `HOME` (the `. "$HOME/.cargo/env"`
    /// exception needs the hook's own `HOME`).
    home_assigned: bool,
    /// The names a declaring statement of the line gives the numeric
    /// attribute; `None` when one of them is not a literal name.
    int_names: Option<Vec<String>>,
}

impl InertCtx {
    /// `hooks_inert`: the line's [`shell_modes`] found no alias / trap / hook
    /// that may bind (`!modes.alias`). Passed in, not recomputed here, because
    /// [`shell_modes`] itself reaches this type (a trap body is judged with
    /// `false`: a hook defined inside a hook body is never inert).
    pub(super) fn new(cmd: &str, hooks_inert: bool) -> Self {
        let words = quote_aware_words(cmd);
        let numeric_attr = words
            .iter()
            .any(|w| matches!(w.as_str(), "integer" | "float"))
            || (words
                .iter()
                .any(|w| matches!(w.as_str(), "declare" | "typeset" | "local"))
                && words.iter().any(|w| {
                    w.starts_with('-') && !w.starts_with("--") && w.contains(['i', 'F', 'E'])
                }));
        let home_assigned = words.iter().any(|w| {
            let w = w.trim_start_matches(['(', '{']);
            word_binds_name(w, "HOME") || w.starts_with("HOME[")
        }) || words
            .iter()
            .any(|w| matches!(w.as_str(), "read" | "unset" | "eval"));
        // Names given the attribute, per declaring statement; `None` = a
        // declared word is not a literal name (`declare -i $v`): any name may
        // have it.
        let mut int_names: Option<Vec<String>> = Some(Vec::new());
        for seg in super::split_segments_with_separators(cmd) {
            let sw = quote_aware_words(&seg.text);
            let mut it = sw.iter().map(|w| w.trim_start_matches(['(', '{']));
            let Some(h) = it.find(|w| !w.is_empty() && !STRUCTURE_WORDS.contains(w)) else {
                continue;
            };
            if !matches!(h, "integer" | "float" | "declare" | "typeset" | "local") {
                continue;
            }
            for w in it {
                if w.starts_with('-') || w.starts_with('+') {
                    continue;
                }
                let name = w.split('=').next().unwrap_or(w);
                if is_shell_identifier(name) {
                    if let Some(v) = int_names.as_mut() {
                        v.push(name.to_string());
                    }
                } else {
                    int_names = None;
                }
            }
        }
        InertCtx {
            int_names,
            numeric_attr,
            home_assigned,
            functions: if defines_shell_function(cmd) {
                defined_function_names(cmd)
            } else {
                Vec::new()
            },
            hooks_inert,
        }
    }

    /// True only when statement `seg` (index `idx` of `cmd`) is positively
    /// known to bind no variable and run no hook.
    ///
    /// `assignments_ok`: plain `NAME=literal` words in the statement are
    /// acceptable (the caller reads assignments itself and the line-wide
    /// [`shell_modes`] already judged their arithmetic); a trap / alias body
    /// passes `false`, because there an assignment IS the rebind.
    pub(super) fn segment_is_inert(
        &self,
        cmd: &str,
        idx: usize,
        seg: &str,
        assignments_ok: bool,
        known: &[(&str, &str)],
    ) -> bool {
        let words = strip_redirections(quote_aware_words(seg));
        let mut rest: &[String] = &words;
        // Strip structure and function-definition tokens.
        loop {
            let Some(first) = rest.first() else {
                return true;
            };
            let t = first.trim_start_matches(['(', '{']);
            if t.is_empty() || STRUCTURE_WORDS.contains(&t) {
                rest = &rest[1..];
            } else if t == "function" {
                // `function NAME [()] [{]`: a definition runs nothing.
                rest = &rest[1..];
                if rest.is_empty() {
                    return true;
                }
                rest = &rest[1..];
            } else if is_function_definition_word(t) {
                rest = &rest[1..];
            } else if t.ends_with(')') && !t.contains('(') && !t.contains('$') {
                // A `case` pattern label (`a|b)`).
                rest = &rest[1..];
            } else {
                break;
            }
        }
        let Some(first) = rest.first() else {
            return true;
        };
        let first = first.trim_start_matches(['(', '{']);
        // `for ((…))` / `((…))`: inert only when the arithmetic provably
        // assigns nothing; every other `for` binds its loop variable.
        if first == "for" {
            if rest.get(1).is_some_and(|w| w.starts_with("((")) {
                return !segment_arithmetic_may_assign(cmd, idx, seg);
            }
            // `for NAME in WORDS`: binds only NAME, and an assignment to a
            // numeric-attribute name evaluates the value as arithmetic, so the
            // loop is inert only when the line gives no name that attribute.
            let name_ok = rest.get(1).is_some_and(|n| is_shell_identifier(n));
            let shape_ok = match rest.get(2).map(String::as_str) {
                None => true,
                Some("in") => true,
                Some(_) => false,
            };
            // In a hook body (`assignments_ok == false`) the loop variable
            // binding IS the rebind.
            return assignments_ok
                && name_ok
                && shape_ok
                && !self.numeric_attr
                && rest.iter().skip(3).all(|w| !word_runs_in_parent(w));
        }
        if first.starts_with("((") {
            return !segment_arithmetic_may_assign(cmd, idx, seg);
        }
        if first == "case" {
            return rest.len() == 3 && rest[2] == "in" && !rest[1].contains(['$', '`']);
        }
        // Plain prefix assignments (`FOO=bar cmd`, or a statement of only
        // assignments): the name must be an identifier and the value not an
        // array; a subscripted target (`a[X]=1`) is arithmetic.
        let mut at = 0;
        while let Some(w) = rest.get(at) {
            if !is_plain_assignment_word(w) {
                break;
            }
            at += 1;
        }
        if at > 0 && !assignments_ok {
            return false;
        }
        // Assigning a name that has the integer / float attribute evaluates
        // the value as arithmetic (`n='P=1'` binds P): with such a name on the
        // line only a plain decimal value is known to evaluate to itself.
        if self.numeric_attr
            && rest[..at].iter().any(|w| {
                let name = w.split('=').next().unwrap_or(w).trim_end_matches('+');
                if self
                    .int_names
                    .as_ref()
                    .is_some_and(|names| !names.iter().any(|n| n == name))
                {
                    return false;
                }
                let v = w.split_once('=').map_or("", |(_, v)| v);
                let v = v.strip_prefix(['-', '+']).unwrap_or(v);
                v.is_empty() || !v.chars().all(|c| c.is_ascii_digit())
            })
        {
            return false;
        }
        let rest = &rest[at..];
        let Some(head_word) = rest.first() else {
            return true;
        };
        // A head that is a reference to the name being tracked, whose value
        // the caller fixed to an absolute path, is that path.
        let referenced = known.iter().find_map(|(n, v)| {
            let h = head_word.trim_matches('"');
            let r = h
                .strip_prefix("${")
                .and_then(|s| s.strip_suffix('}'))
                .or(h.strip_prefix('$'));
            (r == Some(*n) && v.starts_with('/') && !v.contains(['$', '`', '"', '\'', ' ', '\\']))
                .then(|| (*v).to_string())
        });
        let Some(head) = referenced.or_else(|| unquote_literal_value(head_word)) else {
            return false;
        };
        let args = &rest[1..];
        if args.iter().any(|w| word_runs_in_parent(w)) {
            return false;
        }
        // A path head keeps its slash for the external test:
        // `normalized_command` reduces it to the basename (`p.sh`), which
        // would then be looked up as a bare name.
        let path_head = head.contains('/').then(|| head.clone());
        let head = normalized_command(&head);
        // A function of the line shadows every builtin / external of its
        // name (`echo(){ P=1; }`): a call may run any body.
        if self.functions.contains(&head) {
            return false;
        }
        if matches!(head.as_str(), "trap" | "alias" | "unalias") {
            return self.hooks_inert;
        }
        // rustup's PATH setup (user ruling 2026-11-18, r21): `.` / `source` of
        // exactly `$HOME/.cargo/env`, with `HOME` not touched by the line.
        if matches!(head.as_str(), "." | "source") {
            return !self.home_assigned
                && at == 0
                && args.len() == 1
                && matches!(
                    unquote_cargo_env(&args[0]).as_deref(),
                    Some("$HOME/.cargo/env" | "${HOME}/.cargo/env")
                );
        }
        if let Some(ok) = inert_builtin_ok(&head, args) {
            return ok;
        }
        if self.functions.contains(&head) {
            return false;
        }
        external_is_inert(path_head.as_deref().unwrap_or(&head))
    }
}

/// The word without one pair of enclosing double quotes (the `$` stays: it is
/// the point of the comparison).
fn unquote_cargo_env(w: &str) -> Option<String> {
    let inner = match (w.strip_prefix('"'), w.ends_with('"')) {
        (Some(s), true) => s.strip_suffix('"')?,
        _ => w,
    };
    Some(inner.to_string())
}

/// `NAME=value` with a plain identifier name (optionally `+=`) and a value
/// that is not an array.
fn is_plain_assignment_word(w: &str) -> bool {
    let Some(eq) = w.find('=') else {
        return false;
    };
    let name = w[..eq].trim_end_matches('+');
    is_shell_identifier(name)
        && !w[eq + 1..].starts_with('(')
        && (is_assignment(w) || w[..eq].ends_with('+'))
}

/// `NAME()` / `NAME(){` as one token.
fn is_function_definition_word(t: &str) -> bool {
    let t = t.strip_suffix('{').unwrap_or(t);
    match t.strip_suffix("()") {
        Some(name) => {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
        }
        None => false,
    }
}

/// Names of the functions the line defines (`NAME()`, `NAME ()`,
/// `function NAME`). Over-collecting only costs a resolution.
fn defined_function_names(cmd: &str) -> Vec<String> {
    let words = quote_aware_words(cmd);
    let mut out = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let w = w.trim_start_matches(['(', '{']);
        if w == "function" {
            if let Some(n) = words.get(i + 1) {
                out.push(n.split(['(', '{']).next().unwrap_or(n).to_string());
            }
        } else if let Some(p) = w.find("()") {
            out.push(w[..p].to_string());
        } else if words.get(i + 1).is_some_and(|n| n.starts_with("()")) {
            out.push(w.to_string());
        } else if let Some(p) = w.find('(') {
            if p > 0 {
                out.push(w[..p].to_string());
            }
        }
    }
    out
}

/// True when the argument word holds something that executes in the PARENT
/// shell while the word is expanded: a glob qualifier / group (`*(e:cmd:)`,
/// any unquoted `(` other than the start of `$(…)`, `<(…)`, `>(…)`, which
/// run in a subshell).
fn word_runs_in_parent(w: &str) -> bool {
    let chars: Vec<char> = w.chars().collect();
    let (mut in_s, mut in_d) = (false, false);
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && !in_s {
            i += 2;
            continue;
        }
        if c == '\'' && !in_d {
            in_s = !in_s;
        } else if c == '"' && !in_s {
            in_d = !in_d;
        } else if c == '(' && !in_s && !in_d {
            let after_subst = i > 0 && matches!(chars[i - 1], '$' | '<' | '>');
            if !after_subst {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// A word with a `/` is a path: the shell runs the file in a child process
/// (never a builtin; a function of that name is excluded by the caller), so
/// it cannot bind a variable of this shell. A bare name must be in
/// [`INERT_EXTERNALS`].
fn external_is_inert(head: &str) -> bool {
    if head.contains('/') {
        return !head.contains(['$', '`', '*', '?']);
    }
    INERT_EXTERNALS.contains(&head)
}

/// `words` without redirections (`> f`, `2>&1`, `<<< v`, `>"$f"`): their
/// operands are expanded but never run. An operator word takes the next word.
fn strip_redirections(words: Vec<String>) -> Vec<String> {
    let mut out = Vec::with_capacity(words.len());
    let mut it = words.into_iter();
    while let Some(w) = it.next() {
        let t = w.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
        if (t.starts_with('>') || t.starts_with('<'))
            && !t.starts_with("<(")
            && !t.starts_with(">(")
        {
            if t.chars().all(|c| matches!(c, '>' | '<' | '&' | '|' | '-')) {
                it.next();
            }
            continue;
        }
        out.push(w);
    }
    out
}

/// `Some(verdict)` for a shell builtin / keyword head this table knows,
/// `None` for any other head. An unlisted builtin is therefore NOT inert
/// (it is not in [`INERT_EXTERNALS`] either).
fn inert_builtin_ok(head: &str, args: &[String]) -> Option<bool> {
    let lit = |w: &String| unquote_literal_value(w);
    Some(match head {
        ":" | "true" | "false" | "pwd" | "cd" | "test" | "[" | "[[" | "echo" => true,
        // `shift N` evaluates N as arithmetic in zsh.
        "shift" => args.is_empty(),
        // Only the `%s`-family conversions: `%d` & co. evaluate their operand
        // as arithmetic in zsh, `*` takes a numeric operand, `-v` binds.
        "printf" => printf_args_inert(args),
        "export" | "readonly" | "local" | "integer" | "float" | "declare" | "typeset" => {
            declaration_args_inert(head, args)
        }
        "unset" => {
            !args.is_empty()
                && args
                    .iter()
                    .all(|w| lit(w).is_some_and(|v| is_shell_identifier(&v)))
        }
        "set" => set_args_inert(args),
        _ => return None,
    })
}

/// `printf` as the TEXT path sees it: any `-v` (binds a name) is not inert.
fn printf_args_inert(args: &[String]) -> bool {
    let words: Vec<Option<String>> = args.iter().map(|w| unquote_literal_value(w)).collect();
    if words.iter().flatten().any(|w| w.starts_with("-v")) {
        return false;
    }
    printf_literals_inert(&words)
}

/// `printf` operands (`None` = not a determined literal) that bind nothing:
/// `-v NAME` options are skipped (the caller models the name), the format is
/// a literal whose conversions are `%s %b %c %q %%` (any operand) or numeric
/// ones with ONLY plain-number operands — zsh evaluates a numeric
/// conversion's operand as arithmetic (measured 2026-11-28, zsh 5.9), so
/// `X='P=1'; printf '%d' X` binds `P`. `*` widths, unknown
/// options and an undetermined format are not inert.
pub(crate) fn printf_literals_inert(words: &[Option<String>]) -> bool {
    let mut at = 0;
    while let Some(Some(w)) = words.get(at) {
        match w.as_str() {
            "-v" => at += 2,
            "--" => at += 1,
            o if o.starts_with("-v") => at += 1,
            o if o.starts_with('-') && o.len() > 1 => return false,
            _ => break,
        }
    }
    let Some(Some(fmt)) = words.get(at) else {
        return at >= words.len();
    };
    let operands = &words[at + 1..];
    let plain_numbers = operands.iter().all(|o| {
        o.as_deref().is_some_and(|v| {
            !v.is_empty()
                && v.trim_start_matches('-')
                    .chars()
                    .all(|c| c.is_ascii_digit())
        })
    });
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '%' {
            i += 1;
            continue;
        }
        i += 1;
        while i < chars.len() && matches!(chars[i], '-' | '+' | ' ' | '#' | '0'..='9' | '.') {
            i += 1;
        }
        match chars.get(i) {
            Some('s' | 'b' | 'c' | 'q' | '%') => i += 1,
            Some(
                'd' | 'i' | 'o' | 'u' | 'x' | 'X' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'a' | 'A',
            ) if plain_numbers => {
                i += 1;
            }
            _ => return false,
        }
    }
    true
}

/// Shell builtins and reserved words of bash and zsh (the closed set; an
/// external program is not in it). A name in this set that is not in
/// [`INERT_PLAIN_BUILTINS`] and that the evaluator does not model may bind a
/// variable or run a hook in ways the line does not show, so the evaluator
/// makes its state opaque after it ([`builtin_may_bind`]).
const SHELL_BUILTINS: &[&str] = &[
    ".",
    ":",
    "[",
    "[[",
    "alias",
    "autoload",
    "bg",
    "bind",
    "bindkey",
    "break",
    "builtin",
    "bye",
    "caller",
    "cd",
    "chdir",
    "command",
    "compcall",
    "compctl",
    "compdef",
    "compgen",
    "complete",
    "compopt",
    "continue",
    "coproc",
    "declare",
    "dirs",
    "disable",
    "disown",
    "echo",
    "echotc",
    "echoti",
    "emulate",
    "enable",
    "eval",
    "exec",
    "exit",
    "export",
    "false",
    "fc",
    "fg",
    "float",
    "for",
    "foreach",
    "function",
    "functions",
    "getln",
    "getopts",
    "hash",
    "help",
    "history",
    "if",
    "integer",
    "jobs",
    "kill",
    "let",
    "limit",
    "local",
    "log",
    "logout",
    "mapfile",
    "noglob",
    "nocorrect",
    "popd",
    "print",
    "printf",
    "pushd",
    "pushln",
    "pwd",
    "r",
    "read",
    "readarray",
    "readonly",
    "rehash",
    "repeat",
    "return",
    "sched",
    "select",
    "set",
    "setopt",
    "shift",
    "shopt",
    "source",
    "suspend",
    "test",
    "time",
    "times",
    "trap",
    "true",
    "ttyctl",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unfunction",
    "unhash",
    "unlimit",
    "unset",
    "unsetopt",
    "until",
    "vared",
    "wait",
    "whence",
    "where",
    "which",
    "while",
    "zcompile",
    "zformat",
    "zle",
    "zmodload",
    "zparseopts",
    "zpty",
    "zregexparse",
    "zstyle",
    "ztcp",
    "zsocket",
    "zstat",
    "sysread",
    "syswrite",
    "sysopen",
    "sysseek",
    "syserror",
    "systell",
    "strftime",
    "zftp",
    "zprof",
    "getcap",
    "setcap",
    "cap",
    "clone",
    "comparguments",
    "compdescribe",
    "compfiles",
    "compgroups",
    "compquote",
    "comptags",
    "comptry",
    "compvalues",
    "add-zsh-hook",
];

/// Builtins with no variable / option / hook effect for any arguments.
const INERT_PLAIN_BUILTINS: &[&str] = &[
    ":", "true", "false", "echo", "pwd", "test", "[", "[[", "exit", "return", "kill", "jobs", "bg",
    "fg", "disown", "times", "type", "which", "where", "whence",
];

/// True for a shell builtin / reserved word that may bind a variable or run
/// a hook and that the caller has not modelled (closed-world rule: an
/// external program is not a builtin, so it is not asked about here).
fn builtin_may_bind(name: &str) -> bool {
    SHELL_BUILTINS.contains(&name) && !INERT_PLAIN_BUILTINS.contains(&name)
}

/// Builtins after which the evaluator's state is opaque (moved here from
/// `ast/eval.rs`: rule tables live with the rule data, backlog 48bf8ea5).
pub(crate) const OPAQUE_BUILTINS: &[&str] = &[
    "eval", "source", ".", "trap", "alias", "unalias", "enable", "shopt", "builtin", "command",
];

/// POSIX special builtins: a prefix assignment on one persists.
pub(crate) const SPECIAL_BUILTINS: &[&str] = &[
    ":", ".", "break", "continue", "eval", "exec", "exit", "export", "readonly", "return", "set",
    "shift", "times", "trap", "unset", "source",
];

/// Builtins the AST evaluator has its own arm for (their effects are
/// modelled there), so the closed-world rule of [`hidden_binding`] skips them.
const EVALUATOR_MODELLED: &[&str] = &[
    "cd",
    "pushd",
    "popd",
    "set",
    "let",
    "exec",
    "break",
    "continue",
    "export",
    "declare",
    "typeset",
    "local",
    "readonly",
    "read",
    "mapfile",
    "readarray",
    "getopts",
    "unset",
    "wait",
    ".",
    "source",
    "eval",
    "trap",
    "alias",
    "unalias",
    "enable",
    "shopt",
    "builtin",
    "command",
    "printf",
];

/// Why running `name args` may bind a variable or run a hook that the text
/// does not show, for the AST evaluator (`None`: nothing hidden):
/// * `printf` / `shift` with an operand zsh evaluates as arithmetic
///   (`X='P=1'; printf '%d' X`, `shift X` bind `P`);
/// * any other shell builtin the evaluator does not model and the inert table
///   does not list (`repeat`, `float`, `select`, `print -v`, ...). An external
///   program is not in [`SHELL_BUILTINS`] and cannot bind.
pub(crate) fn hidden_binding(name: &str, args: &[Word]) -> Option<&'static str> {
    let lits: Vec<Option<String>> = args
        .iter()
        .map(|a| {
            if let Value::Literal(s) = &a.value {
                Some(s.clone())
            } else {
                None
            }
        })
        .collect();
    match name {
        "printf" if !printf_literals_inert(&lits) => {
            Some("printf with an operand zsh may evaluate as arithmetic")
        }
        "shift"
            if !lits.iter().all(|l| {
                l.as_deref()
                    .is_some_and(|s| s.chars().all(|c| c.is_ascii_digit()))
            }) =>
        {
            Some("shift with an operand zsh evaluates as arithmetic")
        }
        n if builtin_may_bind(n) && !EVALUATOR_MODELLED.contains(&n) => {
            Some("a shell builtin that may bind variables ran")
        }
        _ => None,
    }
}

/// True when the declaration operand `w` has an expansion that may run something. Only for
/// `export` / `readonly` (they evaluate no value as arithmetic) a plain `$NAME` / `${NAME}` is
/// allowed: `export PATH=/opt/bin:$PATH` runs nothing (backlog d7101a29); `$(`, a backquote, any
/// other `$` form (`${X:-..}`, `$((..))`) and every other head stay not inert.
pub(super) fn has_unplain_expansion(head: &str, w: &str) -> bool {
    if !w.contains(['$', '`']) {
        return false;
    }
    if !matches!(head, "export" | "readonly") || w.contains('`') {
        return true;
    }
    let b = w.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'$' {
            i += 1;
            continue;
        }
        let braced = b.get(i + 1) == Some(&b'{');
        let start = if braced { i + 2 } else { i + 1 };
        let mut j = start;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_') {
            j += 1;
        }
        let ident_ok = j > start && !b[start].is_ascii_digit();
        if !ident_ok || (braced && b.get(j) != Some(&b'}')) {
            return true;
        }
        i = if braced { j + 1 } else { j };
    }
    false
}

/// `export` / `readonly` / `local` / `integer` / `float` / `declare` /
/// `typeset` with only the attribute letters `i F E x g r` and operands
/// `NAME` / `NAME=literal` (no subscript, no array value, no expansion).
fn declaration_args_inert(head: &str, args: &[String]) -> bool {
    for w in args {
        let Some(v) = unquote_literal_value(w) else {
            return false;
        };
        if let Some(flags) = v.strip_prefix('-').filter(|f| !f.is_empty()) {
            let allowed = matches!(head, "declare" | "typeset" | "local")
                && flags
                    .chars()
                    .all(|c| matches!(c, 'i' | 'F' | 'E' | 'x' | 'g' | 'r'));
            if !allowed {
                return false;
            }
            continue;
        }
        let name = v.split('=').next().unwrap_or(&v);
        if !is_shell_identifier(name) || has_unplain_expansion(head, w) {
            return false;
        }
        if v.split_once('=')
            .is_some_and(|(_, val)| val.starts_with('('))
        {
            return false;
        }
    }
    true
}

fn set_args_inert(args: &[String]) -> bool {
    let mut it = args
        .iter()
        .filter_map(|w| unquote_literal_value(w))
        .peekable();
    if args.iter().any(|w| unquote_literal_value(w).is_none()) {
        return false;
    }
    while let Some(a) = it.next() {
        let flags = a.strip_prefix(['-', '+']).unwrap_or("\0");
        if !flags.is_empty() && flags.chars().all(|c| matches!(c, 'e' | 'u' | 'x')) {
            continue;
        }
        if flags == "o" {
            // A named option binds no variable; `posix` (which changes what a
            // prefix assignment does) is read line-wide as `modes.posix`.
            match it.next().as_deref() {
                Some(o) if is_shell_identifier(o) => continue,
                _ => return false,
            }
        }
        return false;
    }
    true
}

/// Some statement of the line is a `declare` / `typeset` / `local` / `export`
/// / `readonly` / `integer` / `float` whose flags or operands are NOT
/// positively known to leave later assignments alone (`typeset -T Q P` ties
/// two names so a later `Q=…` rebinds P; `-n` namerefs, `-i` on `export` /
/// `readonly`, arrays, subscripts, expansions ...). A binding made anywhere on
/// such a line is not believed (backlog 48bf8ea5, f3301770): the tie outlives
/// the statement, so the per-statement order rule cannot see it.
pub(super) fn line_has_unknown_declaration(cmd: &str) -> bool {
    super::split_segments_with_separators(cmd)
        .iter()
        .any(|seg| {
            // ANY word that spells a declaration builtin counts, wherever it
            // sits (`builtin typeset`, `command typeset`, `noglob`, `time`,
            // `!`, `{ typeset …; }`, a function body, a quoted or backslashed
            // spelling): what stands in front of it is not enumerated, so a
            // prefix we do not know cannot hide the tie.
            let words = strip_redirections(quote_aware_words(&seg.text));
            words.iter().enumerate().any(|(i, w)| {
                let t = w.trim_start_matches(['(', '{']);
                let bare = unquote_literal_value(t).unwrap_or_else(|| t.to_string());
                let head = normalized_command(bare.trim_start_matches('\\'));
                matches!(
                    head.as_str(),
                    "declare" | "typeset" | "local" | "export" | "readonly" | "integer" | "float"
                ) && !declaration_args_inert(&head, &words[i + 1..])
            })
        })
}

/// A quoted word standing ALONE as the command word, with a `/`, is the
/// relative program file it spells (`"BIN=/bin/rm"` runs `./BIN=/bin/rm` in a
/// child process; measured, see the test
/// `invariance_a_wholly_quoted_word_is_a_command_not_a_rebinding`): it cannot
/// bind a variable of this shell (backlog 97220c6f).
pub(super) fn is_quoted_program_path(w: &str) -> bool {
    w.len() >= 2
        && matches!(w.as_bytes()[0], b'"' | b'\'')
        && w.ends_with(&w[..1])
        && w.contains('/')
        && !w[1..w.len() - 1].contains(&w[..1])
        && !w.contains(['$', '`', '\\'])
}

/// A trap body that binds nothing: parsed, every command has a determined
/// head that is not in `BINDER_WORDS`, no assignment, no arithmetic
/// context. Such a body is inert whichever signal runs it.
pub(super) fn trap_body_binds_nothing(body: &str) -> bool {
    use super::ast::{analyze, Analysis};
    if ["((", "[[", "-v", "$[", "${", "`"]
        .iter()
        .any(|p| body.contains(p))
    {
        return false;
    }
    let Analysis::Known(script) = analyze(body) else {
        return false;
    };
    let parsed_ok = script.commands.iter().all(|sc| {
        sc.assignments.is_empty()
            && sc.argv.first().is_some_and(|w| {
                matches!(&w.value, Value::Literal(h) if !super::vars::BINDER_WORDS.contains(&h.as_str()))
            })
    });
    // Structural rule (backlog 48bf8ea5): every statement of the body must
    // ALSO be positively known inert (head in the inert tables; no assignment,
    // loop, array subscript or hook-binding builtin) — a `for P in …` body or
    // a bare `P=…` has no entry in `script.commands` that shows the bind.
    let ctx = InertCtx::new(body, false);
    parsed_ok
        && super::split_segments(body)
            .iter()
            .enumerate()
            .all(|(i, s)| ctx.segment_is_inert(body, i, s, false, &[]))
}

/// `chars[start..name_end]` is a name written as `NAME=<decimal literal>` in
/// an arithmetic expression (`for ((i=0;i<3;i++))`): the index just past the
/// literal. From there on NAME holds that number and the literal evaluates to
/// nothing but itself. `$X=1` / `{X=1` / `[X=1` spell a name by expansion or
/// subscript, not X itself, so they never match (backlog 48bf8ea5).
pub(super) fn decimal_assignment_end(
    chars: &[char],
    start: usize,
    name_end: usize,
) -> Option<usize> {
    if start > 0 && matches!(chars[start - 1], '$' | '{' | '[') {
        return None;
    }
    let mut j = name_end;
    while chars.get(j).is_some_and(|c| c.is_whitespace()) {
        j += 1;
    }
    if chars.get(j) != Some(&'=') || chars.get(j + 1) == Some(&'=') {
        return None;
    }
    let mut k = j + 1;
    while chars.get(k).is_some_and(|c| c.is_whitespace()) {
        k += 1;
    }
    let digits = k;
    while chars.get(k).is_some_and(char::is_ascii_digit) {
        k += 1;
    }
    (k > digits
        && !chars
            .get(k)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == '_'))
    .then_some(k)
}

/// The line's alias / hook flag comes ONLY from `.` / `source` statements: the
/// line without them leaves it unset, and the line has no loop or
/// here-document. Such a source runs unknown text, which ends every binding
/// made BEFORE it; a binding made AFTER it is what the line says (the AST
/// evaluator, `ast::eval`, keeps both facts), so the string-level resolvers do
/// not need to give the whole line up for it.
pub(super) fn alias_comes_only_from_source(cmd: &str) -> bool {
    if cmd.contains("<<")
        || quote_aware_words(cmd)
            .iter()
            .any(|w| matches!(w.as_str(), "for" | "while" | "until" | "select" | "repeat"))
    {
        return false;
    }
    let segs = super::split_segments_with_separators(cmd);
    let is_source = |text: &str| {
        quote_aware_words(text)
            .iter()
            .find(|w| !is_assignment(w))
            .is_some_and(|w| matches!(w.trim_start_matches(['(', '{']), "." | "source"))
    };
    if !segs.iter().any(|s| is_source(&s.text)) {
        return false;
    }
    let rest: Vec<&str> = segs
        .iter()
        .filter(|s| !is_source(&s.text))
        .map(|s| s.text.as_str())
        .collect();
    !shell_modes(&rest.join("\n")).alias
}

/// The line's alias / hook flag is set by statement `seg_idx` ALONE: the line
/// without that statement leaves it unset, and the line has no loop (a later
/// pass of a loop would run the statement's effect before an earlier one) and
/// no here-document. Used for a command word that resolves to `eval` /
/// `source` (`E=eval; $E 'rm -rf /etc'`): what that statement defines runs
/// AFTER the word is read, and the rewritten `eval …` is judged by the rules
/// of the spelled-out command (backlog 48bf8ea5).
pub(super) fn alias_comes_only_from_statement(
    cmd: &str,
    seg_idx: usize,
    segs: &[super::segment::SeparatedSegment],
) -> bool {
    if segs.get(seg_idx).is_none()
        || cmd.contains("<<")
        || quote_aware_words(cmd)
            .iter()
            .any(|w| matches!(w.as_str(), "for" | "while" | "until" | "select" | "repeat"))
    {
        return false;
    }
    let rest: Vec<&str> = segs
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != seg_idx)
        .map(|(_, s)| s.text.as_str())
        .collect();
    !shell_modes(&rest.join("\n")).alias
}

/// `name` is a function the line defines exactly once, with a simple brace
/// body (no nested group), and every statement of that body is positively
/// known inert: calling it binds no variable and runs no hook. Anything else
/// (not found, defined twice, nested `{`, no closing `}`) is `false`.
pub(super) fn called_function_body_is_inert(cmd: &str, name: Option<&str>) -> bool {
    let Some(name) = name else {
        return false;
    };
    if !is_shell_identifier(name) {
        return false;
    }
    let segs = super::split_segments_with_separators(cmd);
    let defs: Vec<usize> = segs
        .iter()
        .enumerate()
        .filter(|(_, s)| defined_function_names(&s.text).iter().any(|n| n == name))
        .map(|(i, _)| i)
        .collect();
    let [def] = defs[..] else {
        return false;
    };
    let t = segs[def].text.trim_start();
    let Some(brace) = t.find('{') else {
        return false;
    };
    let mut body: Vec<&str> = vec![&t[brace + 1..]];
    let mut closed = false;
    for s in &segs[def + 1..] {
        if s.text.trim() == "}" {
            closed = true;
            break;
        }
        body.push(&s.text);
    }
    if !closed || body.iter().any(|b| b.contains(['{', '}'])) {
        return false;
    }
    let ctx = InertCtx::new(cmd, false);
    body.iter()
        .all(|b| ctx.segment_is_inert(cmd, def, b, false, &[]))
}

/// The two names a zsh `typeset -T A B` / `declare -T A B` ties (assigning
/// either assigns the other). The declaration builtin is looked for at ANY
/// word position (behind `noglob`, `time`, `!`, `{`, redirections, a function
/// body ...) and flags are read through quotes (`"-T"`), so a prefix this
/// crate does not enumerate cannot hide the tie.
pub(super) fn tie_pair<S: AsRef<str>>(words: &[S]) -> Option<(String, String)> {
    let words = strip_redirections(words.iter().map(|w| w.as_ref().to_string()).collect());
    let lit = |w: &String| unquote_literal_value(w).unwrap_or_else(|| w.to_string());
    for (i, w) in words.iter().enumerate() {
        let t = w.trim_start_matches(['(', '{']);
        let bare = unquote_literal_value(t).unwrap_or_else(|| t.to_string());
        let head = normalized_command(bare.trim_start_matches('\\'));
        if !matches!(
            head.as_str(),
            "typeset" | "declare" | "local" | "export" | "readonly"
        ) {
            continue;
        }
        let rest: Vec<String> = words[i + 1..]
            .iter()
            .take_while(|w| !matches!(w.as_str(), ";" | "}" | "&&" | "||"))
            .map(lit)
            .collect();
        if !rest
            .iter()
            .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('T'))
        {
            continue;
        }
        let mut names = rest
            .iter()
            .filter(|w| !w.starts_with('-'))
            .map(|w| w.split('=').next().unwrap_or(w).to_string());
        if let (Some(a), Some(b)) = (names.next(), names.next()) {
            return Some((a, b));
        }
    }
    None
}
