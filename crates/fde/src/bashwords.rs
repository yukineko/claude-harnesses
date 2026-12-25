//! A small, conservative shell lexer for the gate's Bash path check (contract
//! C2). Not a shell parser: it only splits a command into words and says
//! which words it can turn into a literal path and which it cannot.
//!
//! * Words are split on unquoted whitespace (newline included) and on the
//!   unquoted operator characters `; & | ( ) < >`, so a redirect target such
//!   as `>file` or `2>file` becomes its own word `file`.
//! * Single quotes are literal. Double quotes keep their content, but a `$` or
//!   backtick inside them is still an expansion; inside double quotes a
//!   backslash escapes only `$`, backtick, `"`, `\` and newline. An unquoted
//!   backslash escapes the next character (backslash-newline is a line
//!   continuation and vanishes).
//! * A word is *unresolvable* when it contains an unquoted or double-quoted
//!   `$` or backtick, an unquoted `{`, an unsafe glob (an unquoted `*`, `?` or
//!   `[` in a word that is absolute, `~`-leading, has `..`, `=`, or a
//!   dot-leading glob component; a safe one becomes [`WordPath::Glob`], which
//!   the gate expands in the cwd. The `=` rule does not apply to an
//!   `--opt=glob` argument of a command shown read-only: there the whole word
//!   and the part after the first `=` are each judged by the other rules),
//!   ends in a dangling
//!   unquoted backslash, or starts with an unquoted `~` not followed by `/` or
//!   the end of the word (`~user`). A leading `~` / `~/` expands to `$HOME`;
//!   with `HOME` unset or empty the word is unresolvable.
//! * An unterminated quote makes the whole command unresolvable.
//! * For a word with an unquoted `=` after its first character (`--opt=value`,
//!   `NAME=value`, `of=value`), the part after the first such `=` is a further
//!   path candidate, with the same tilde rule.
//!
//! What it does not see (documented limits): aliases, functions and `PATH`
//! resolution; `cd` inside the command (every relative word resolves against
//! the payload cwd); paths a program computes at run time. Here-doc bodies:
//! the bodies of quoted here-documents (`<<'X'`, `<<"X"`, `<<-'X'`, `<<-"X"`)
//! are not words (`crate::heredoc::strip_quoted_bodies`, fde-t14 R2); unquoted
//! here-doc bodies, and a quoted one with no terminator line, are lexed as words like the rest of the command.
//! A stripped body is not made safe: `bash <<'X'` still runs it, unseen here.

/// One lexed word: its characters with a quoted flag each, the first
/// expansion / glob character found in it (if any), and its spelling in the
/// command (for messages).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Word {
    spelled: String,
    chars: Vec<(char, bool)>,
    expansion: Option<char>,
    /// An unquoted `*`, `?` or `[` (a pathname-expansion glob) was seen.
    glob: bool,
    /// Number of leading characters that are fixed text: everything before
    /// the first expansion character (`$`, backtick, unquoted `{`, a dangling
    /// backslash) or unquoted glob character.
    fixed_len: usize,
    /// Index of the simple command (segment) the word belongs to.
    seg: usize,
    /// The word is the target of an unquoted `>` (write) or `<` (read).
    redir: Redir,
    /// The word directly follows `>&` / `<&` (no space): a file-descriptor duplicate / close
    /// target when it reads `N`, `N-` or `-`, else bash writes the file it names
    /// (see [`cwd::is_fd_target`]).
    dup: bool,
    /// The segment this word is in is the right side of a single `|` / `|&`: the segment index
    /// of the left side (R34-1: what feeds a stdin-fed shell).
    pipe_from: Option<usize>,
    /// Number of `<` of the redirect operator the word follows (1 `< f`, 2 `<<` delimiter,
    /// 3 `<<<` here-string); 0 when it follows none.
    lt: u8,
    /// Indices into `chars` of each `$` / backtick the shell expands (unquoted or
    /// double-quoted; not single-quoted or backslash-escaped).
    active: Vec<usize>,
}

/// Whether a word directly follows an unquoted redirect operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Redir {
    None,
    Out,
    In,
}

/// How the gate scopes an unresolvable word (N10, docs/DESIGN-fde-autonomous-run.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unres {
    /// `$VAR`, substitution, brace, dangling backslash, unterminated quote:
    /// the gate judges the word's fixed leading text (`prefixes` of
    /// [`WordPath::Unresolvable`]) against the area: it denies when that text
    /// may be a prefix / ancestor / member of the area, or when the leading
    /// part is undetermined and the word is a write argument; it allows when
    /// the text shows the word stays outside (unrelated absolute prefix,
    /// cwd-relative prefix resolving elsewhere) or the leading part is
    /// undetermined in a read-only command.
    Other,
    /// A glob (or extglob opener) confined to the cwd subtree that the gate
    /// cannot expand exactly; it can only reach a symlink under the cwd.
    CwdGlob,
    /// Cannot be confined to the cwd (absolute / `~` / `..` / dot-leading
    /// glob, `=`, `~user`, unusable `~`): always undetermined.
    Escaping,
}

/// What one word of the command can be turned into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WordPath {
    /// A literal path text (relative or absolute), with the word it came from.
    Literal { spelled: String, path: String },
    /// A *safe relative glob*: the whole word is a relative pattern with an
    /// unquoted `*`, `?` or `[`, and no `..` / absolute / `~` / `=` /
    /// dot-leading glob component (`$`, backtick and brace never get here).
    /// The caller expands it in the payload cwd. Quoted characters are folded
    /// into `pattern` as backslash-escaped literals.
    Glob { spelled: String, pattern: String },
    /// The gate cannot resolve this word; `why` names the word.
    /// `kind` says how the gate scopes the unresolvable word (N10).
    /// `prefixes` (only for [`Unres::Other`]) are the candidate fixed
    /// leading texts of the word (the text before its first expansion; an
    /// empty string means the leading part is undetermined: it may be
    /// absolute or relative); `write` says whether the word is a redirect
    /// target or an argument of a write-capable command (see
    /// [`segment_writes`]).
    Unresolvable {
        why: String,
        kind: Unres,
        prefixes: Vec<String>,
        write: bool,
    },
}

/// Lex `command` and turn every word into path candidates (see the module
/// doc). `home` is the value of `HOME` (`None` when unset).
pub fn word_paths(command: &str, home: Option<&str>) -> Vec<WordPath> {
    word_paths_at(command, home, 0)
}

/// Deepest `bash -c '<payload>'` nesting [`word_paths_at`] judges; beyond it the gate denies.
const MAX_CHILD_SHELL_DEPTH: usize = 3;

/// [`word_paths`] at child-shell nesting `depth` (backlog d09306e0).
fn word_paths_at(command: &str, home: Option<&str>, depth: usize) -> Vec<WordPath> {
    // fde-t14 R2: quoted here-document bodies are data, not words.
    let stripped = crate::heredoc::strip_quoted_bodies(command);
    // R6 of the gate false-positive fixes: a same-command `NAME=/literal;` statement lets
    // later `$NAME` uses resolve; see [`substitute_literal_assignments`].
    // R30-1/R30-2: the substitutions judge `$NAME` by its value as ONE word; an IFS change
    // makes bash split the value differently (`t=x:.fde; IFS=:; rm -rf $t`). When the command
    // touches IFS at all, resolve nothing: every `$` word stays unresolved and is denied.
    // d09306e0: variable resolution is an allowlist of SHAPE, not of names: it runs only when
    // every simple command's command word is a plain literal and nothing can evaluate a computed
    // name (subscripts, `$[`, `((`, `[[`, arithmetic-capable builtins); see
    // [`resolution_shape_ok`]. Otherwise every `$` word stays unresolved (denied).
    let stripped = if touches_ifs(&stripped) || !resolution_shape_ok(&stripped) {
        stripped
    } else {
        let s = neutralize_safe_expansions(&stripped);
        substitute_literal_assignments(&s)
    };
    let words = match lex(&stripped) {
        Ok(w) => w,
        Err(partial) => {
            return vec![WordPath::Unresolvable {
                kind: Unres::Other,
                why: format!(
                    "the Bash command has an unterminated quote in `{partial}`, so the fde gate \
                     cannot resolve its words"
                ),
                // The shell never runs a command with an unterminated quote
                // (syntax error / waits for more input), so nothing is
                // written: leading part undetermined, but not a write argument.
                prefixes: vec![String::new()],
                write: false,
            }];
        }
    };
    let writes = segment_writes(&words);
    let mut out = Vec::new();
    let sets = cwd_sets(&words, &stripped, home);
    if let Some(t) = relative_path_entry(&words) {
        out.push(opaque_deny(format!(
            "the Bash command sets `{t}`, a PATH with a relative entry, so a later command word \
             can run a planted file the fde gate cannot see"
        )));
    }
    child_shell_words(&words, home, depth, &sets, &mut out);
    // `!(..)` / `@(..)` / `+(..)` are extglobs only after `shopt -s extglob`;
    // the lexer splits them at `(` so no word looks like a glob. With any
    // shell-state word present, an extglob opener anywhere is undetermined.
    if let Some(what) = shell_state_word(&words) {
        if ["!(", "@(", "+("].iter().any(|p| command.contains(p)) {
            out.push(WordPath::Unresolvable {
                prefixes: Vec::new(),
                write: false,
                kind: Unres::CwdGlob,
                why: format!(
                    "the Bash command uses `{what}` and an extglob opener (`!(`, `@(`, `+(`), \
                     which the fde gate cannot expand, so it cannot show the command stays clear \
                     of the target"
                ),
            });
        }
    }
    let value_words = cwd::unknown_value_words(&words, &sets);
    let mixed_words = mixed::mixed_argument_words(&words, &writes);
    for (i, w) in words.iter().enumerate() {
        // cad33b1d R4: not parsed, so denied whatever its shape.
        if mixed_words.contains(&i) {
            out.push(opaque_deny(mixed::reason(&w.spelled)));
            continue;
        }
        let write = match w.redir {
            Redir::Out => true,
            Redir::In => false,
            Redir::None => writes.get(&w.seg).copied().unwrap_or(true) && !value_words.contains(&i),
        };
        if w.expansion.is_some() {
            out.extend(plain_word_paths(w, write, home));
            continue;
        }
        if w.glob {
            let read_only_arg =
                w.redir == Redir::None && writes.get(&w.seg).copied() == Some(false);
            match shell_state_word(&words) {
                Some(what) => out.push(WordPath::Unresolvable {
                    prefixes: Vec::new(),
                    write: false,
                    kind: Unres::CwdGlob,
                    why: format!(
                        "the Bash word `{}` is a glob but the command also uses `{what}`, which \
                         can change how or where the shell expands it, so the fde gate cannot \
                         show it stays clear of the target",
                        w.spelled
                    ),
                }),
                None => out.extend(glob_paths(w, read_only_arg, home)),
            }
            continue;
        }
        out.extend(plain_word_paths(w, write, home));
    }
    cwd_variant_words(&words, &writes, &sets, home, &mut out);
    out
}

/// The path candidates of one word that is not a glob: an expansion word becomes one
/// [`WordPath::Unresolvable`]; a literal word becomes its [`WordPath::Literal`] candidates.
fn plain_word_paths(w: &Word, write: bool, home: Option<&str>) -> Vec<WordPath> {
    let mut out = Vec::new();
    if let Some(c) = w.expansion {
        out.push(WordPath::Unresolvable {
            prefixes: fixed_prefixes(w, home),
            write,
            kind: Unres::Other,
            why: format!(
                "the Bash word `{}` contains `{c}` (an expansion, substitution, glob or \
                 brace, or a dangling backslash), which the fde gate cannot resolve to a path",
                w.spelled
            ),
        });
        return out;
    }
    let mut candidates: Vec<&[(char, bool)]> = vec![&w.chars];
    if let Some(k) = w
        .chars
        .iter()
        .skip(1)
        .position(|&(c, q)| c == '=' && !q)
        .map(|k| k + 1)
    {
        candidates.push(&w.chars[k + 1..]);
    }
    for cand in candidates {
        match expand_tilde(cand, home) {
            Ok(p) if p.is_empty() => {}
            Ok(path) => out.push(WordPath::Literal {
                spelled: w.spelled.clone(),
                path,
            }),
            Err(why) => out.push(WordPath::Unresolvable {
                prefixes: Vec::new(),
                write: false,
                kind: Unres::Escaping,
                why: format!(
                    "the Bash word `{}` {why}, so the fde gate cannot resolve it to a path",
                    w.spelled
                ),
            }),
        }
    }
    out
}

mod cwd;
mod globs;
mod mixed;
mod stdin_shell;
use cwd::{
    cwd_sets, cwd_variant_words, join_cwd, paths_in_other_cwds, relative_path_entry, Cwd, CwdSet,
};
pub use globs::guarded_globs;

fn word_text(w: &Word) -> String {
    w.chars.iter().map(|&(c, _)| c).collect()
}

/// `NAME=...` (unquoted identifier, then an unquoted `=`); the value may hold expansions.
fn is_assign_shape(w: &Word) -> bool {
    w.chars
        .iter()
        .position(|&(c, q)| c == '=' && !q)
        .is_some_and(|k| {
            k > 0
                && w.chars[..k]
                    .iter()
                    .all(|&(c, q)| !q && (c.is_ascii_alphanumeric() || c == '_'))
        })
}

/// No `$`, backtick, brace, glob, quote or backslash anywhere in the word.
fn is_plain_literal(w: &Word) -> bool {
    w.expansion.is_none() && !w.glob && w.chars.iter().all(|&(_, q)| !q)
}

/// The words of each simple command (redirect targets excluded), in order.
fn segments(words: &[Word]) -> Vec<Vec<&Word>> {
    let mut m: std::collections::BTreeMap<usize, Vec<&Word>> = Default::default();
    for w in words.iter().filter(|w| w.redir == Redir::None) {
        m.entry(w.seg).or_default().push(w);
    }
    m.into_values().collect()
}

/// Index of the command word of a simple command: the first word that is not an env assignment
/// or a plain shell keyword. `None` when there is none.
fn command_index(ws: &[&Word]) -> Option<usize> {
    ws.iter().position(|w| {
        !(is_assign_shape(w) || (is_plain_literal(w) && KEYWORDS.contains(&word_text(w).as_str())))
    })
}

/// d09306e0 (1): whether variable resolution (every rewrite in [`word_paths_at`]) may run at
/// all. An allowlist of SHAPE: every simple command's command word is a plain literal and is not
/// an arithmetic-capable builtin, and nothing in the command can evaluate a computed name
/// (`[`..`]` subscripts in any word, `$[`, `((` / `$((`, `[[`). Otherwise the `$` words stay
/// unresolved and are denied. Unlexable text is not resolvable either.
fn resolution_shape_ok(command: &str) -> bool {
    if command.contains("((") || command.contains("$[") {
        return false;
    }
    let Ok(words) = lex(command) else {
        return false;
    };
    if words.iter().any(|w| {
        let t = word_text(w);
        t.contains('[') && t != "["
    }) {
        return false;
    }
    for ws in segments(&words) {
        let Some(i) = command_index(&ws) else {
            continue;
        };
        if !is_plain_literal(ws[i]) {
            return false;
        }
        let t = word_text(ws[i]);
        if IFS_CAPABLE_WORDS.contains(&t.as_str()) || matches!(t.as_str(), "printf" | "test" | "[")
        {
            return false;
        }
    }
    true
}

/// A word the gate can only deny: it stands for code or a path the gate cannot see.
fn opaque_deny(why: String) -> WordPath {
    WordPath::Unresolvable {
        why,
        kind: Unres::Other,
        prefixes: vec![String::new()],
        write: true,
    }
}

/// Program names that run a `-c` payload as shell code.
const CHILD_SHELLS: &[&str] = &["bash", "sh", "zsh", "dash", "ksh", "ash", "mksh", "fish"];

/// d09306e0 (2)+(3): a command word that is itself an expansion is denied (fail closed); a child
/// shell `-c` payload is judged recursively with the same gate logic (bounded by
/// [`MAX_CHILD_SHELL_DEPTH`]); a payload that is not one literal word, `BASH_ENV` / `ENV` in a
/// command that runs a child shell, and nesting beyond the bound are denied. Position-blind
/// on the shell name within a simple command (so `env`, `command`, `nice`, `exec`, `time`,
/// `xargs`, `sudo` wrappers need no peeling): a false hit only judges more text.
fn child_shell_words(
    words: &[Word],
    home: Option<&str>,
    depth: usize,
    sets: &std::collections::BTreeMap<usize, CwdSet>,
    out: &mut Vec<WordPath>,
) {
    let mut ran_child_shell = false;
    for ws in segments(words) {
        let set: &[Cwd] = ws
            .first()
            .and_then(|w| sets.get(&w.seg))
            .map_or(&[], |s| s.as_slice());
        let Some(i) = command_index(&ws) else {
            continue;
        };
        if ws[i].expansion.is_some() {
            out.push(opaque_deny(format!(
                "the Bash command word `{}` is computed (an expansion), so the fde gate cannot \
                 tell what runs",
                ws[i].spelled
            )));
            continue;
        }
        for k in i..ws.len() {
            let t = word_text(ws[k]);
            if t == "eval" && ws[k].expansion.is_none() {
                // `eval ARGS` runs the joined arguments as shell code, like a `-c` payload.
                let args = &ws[k + 1..];
                if args.iter().any(|w| w.expansion.is_some() || w.glob) {
                    out.push(opaque_deny(
                        "the `eval` arguments are not literal words, so the fde gate cannot \
                         judge what they run"
                            .to_string(),
                    ));
                } else if depth >= MAX_CHILD_SHELL_DEPTH {
                    out.push(opaque_deny(format!(
                        "`eval` is nested deeper than {MAX_CHILD_SHELL_DEPTH} levels, so the \
                         fde gate cannot judge it"
                    )));
                } else if !args.is_empty() {
                    let joined: Vec<String> = args.iter().map(|w| word_text(w)).collect();
                    let inner = word_paths_at(&joined.join(" "), home, depth + 1);
                    paths_in_other_cwds(
                        inner.clone(),
                        set,
                        &joined.join(" "),
                        home,
                        depth + 1,
                        out,
                    );
                    out.extend(inner);
                }
                continue;
            }
            if ws[k].expansion.is_some()
                || !CHILD_SHELLS.contains(&t.rsplit('/').next().unwrap_or(""))
            {
                continue;
            }
            let Some(j) = (k + 1..ws.len()).find(|&j| {
                let f = word_text(ws[j]);
                ws[j].expansion.is_none()
                    && f.starts_with('-')
                    && !f.starts_with("--")
                    && f[1..].contains('c')
            }) else {
                // R34-1: no `-c` payload; a shell that reads its code from stdin.
                ran_child_shell |= stdin_shell::judge(words, &ws, i, k, home, depth, set, out);
                continue;
            };
            ran_child_shell = true;
            let Some(pw) = ws[j + 1..]
                .iter()
                .find(|w| !(is_plain_literal(w) && word_text(w).starts_with('-')))
            else {
                continue;
            };
            if pw.expansion.is_some() || pw.glob {
                out.push(opaque_deny(format!(
                    "the child shell payload `{}` is not one literal word, so the fde gate cannot \
                     judge what it runs",
                    pw.spelled
                )));
            } else if depth >= MAX_CHILD_SHELL_DEPTH {
                out.push(opaque_deny(format!(
                    "child shells are nested deeper than {MAX_CHILD_SHELL_DEPTH} levels at `{}`, \
                     so the fde gate cannot judge them",
                    pw.spelled
                )));
            } else {
                let inner = word_paths_at(&word_text(pw), home, depth + 1);
                paths_in_other_cwds(inner.clone(), set, &word_text(pw), home, depth + 1, out);
                out.extend(inner);
            }
        }
    }
    if ran_child_shell {
        for w in words {
            let t = word_text(w);
            if t.contains("BASH_ENV") || t == "ENV" || t.starts_with("ENV=") {
                out.push(opaque_deny(format!(
                    "the Bash command runs a child shell and sets `{t}`, which makes the shell \
                     read a startup file the fde gate cannot see"
                )));
            }
        }
    }
}

/// A word of the command that changes shell state the gate does not model
/// (glob options, the directory globs expand in): `shopt`, `set`,
/// `GLOBIGNORE`, `cd`, `pushd`, `popd`. Deliberately position-blind: a false
/// hit only turns a glob into a deny, a miss would be a fail-open.
fn shell_state_word(words: &[Word]) -> Option<String> {
    for w in words {
        let text: String = w.chars.iter().map(|&(c, _)| c).collect();
        if text.contains("GLOBIGNORE")
            || matches!(
                text.as_str(),
                "shopt" | "set" | "cd" | "pushd" | "popd" | "chdir" | "builtin" | "command"
            )
        {
            return Some(text);
        }
    }
    None
}

/// Whether the glob `chars` has a bracket class the gate cannot expand exactly:
/// a POSIX class / equivalence class / collating symbol (`[:`, `[=`, `[.`), or
/// a quoted character inside the brackets.
fn has_inexact_class(chars: &[(char, bool)]) -> bool {
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != ('[', false) {
            i += 1;
            continue;
        }
        let mut j = i + 1;
        if matches!(chars.get(j), Some(&('!', false)) | Some(&('^', false))) {
            j += 1;
        }
        if chars.get(j) == Some(&(']', false)) {
            j += 1;
        }
        let end = (j..chars.len()).find(|&k| chars[k] == (']', false));
        let Some(end) = end else {
            // No closing bracket: the shell takes `[` literally.
            i += 1;
            continue;
        };
        let inner = &chars[i + 1..end];
        if inner.iter().any(|&(_, q)| q) {
            return true;
        }
        if inner
            .windows(2)
            .any(|p| p[0].0 == '[' && matches!(p[1].0, ':' | '=' | '.'))
        {
            return true;
        }
        i = end + 1;
    }
    false
}

/// Classify a word that has an unquoted glob character: a safe relative glob
/// ([`WordPath::Glob`]) or `Unresolvable`. Safe means: not absolute, not
/// `~`-leading, no `..` component, no unquoted `=` (unless `allow_eq`; an option value could hide
/// an absolute path), and no glob component starting with `.` (bash may let
/// `.*` match `..`).
///
/// `chars` is the glob text to judge (the whole word, or the value part of an
/// `--opt=value` word); `spelled` is the word as the user wrote it (messages
/// and the resulting [`WordPath`]). `allow_eq` is only set for the whole-word
/// candidate of a read-only `--opt=glob` word (R1): the `=` is then not by
/// itself a reason to give up, because the value part is judged separately as
/// its own candidate.
fn glob_word(spelled: &str, chars: &[(char, bool)], allow_eq: bool) -> WordPath {
    let no = |what: &str, kind: Unres| WordPath::Unresolvable {
        prefixes: Vec::new(),
        write: false,
        kind,
        why: format!(
            "the Bash word `{spelled}` is a glob that {what}, so the fde gate cannot show it \
             stays clear of the target"
        ),
    };
    let bad_component =
        |comp: &str, comp_glob: bool| comp == ".." || (comp_glob && comp.starts_with('.'));
    if matches!(chars.first(), Some(&('/', _)) | Some(&('~', false))) {
        return no("is absolute or starts with `~`", Unres::Escaping);
    }
    if !allow_eq && chars.iter().any(|&(c, q)| c == '=' && !q) {
        return no("contains `=`", Unres::Escaping);
    }
    if has_inexact_class(chars) {
        return no(
            "has a bracket class the gate cannot expand exactly",
            Unres::CwdGlob,
        );
    }
    let mut pattern = String::new();
    let mut comp = String::new();
    let mut comp_glob = false;
    for &(c, q) in chars {
        if c == '/' {
            if bad_component(&comp, comp_glob) {
                return no("has a `..` or dot-leading glob component", Unres::Escaping);
            }
            comp.clear();
            comp_glob = false;
            pattern.push('/');
            continue;
        }
        comp.push(c);
        if !q && "*?[".contains(c) {
            comp_glob = true;
        }
        if q && "*?[]\\".contains(c) {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    if bad_component(&comp, comp_glob) {
        return no("has a `..` or dot-leading glob component", Unres::Escaping);
    }
    WordPath::Glob {
        spelled: spelled.to_string(),
        pattern,
    }
}

/// The path candidates of a glob word. Normally just [`glob_word`] of the whole
/// word, which gives up on an unquoted `=` (R1 before this change: every
/// `--include=*.py` was undetermined). For an `--opt=value` word of a command
/// that is shown read-only (`read_only_arg`: the segment is not write-capable
/// and the word is not a redirect target) the whole word is judged as a
/// cwd-relative glob and the part after the first `=` as a further candidate
/// (a glob judged by the same rules, so an absolute / `~` / `..` / dot-leading
/// value stays undetermined; a value without a glob character is a literal
/// path judged like any other). For a write-capable command, a redirect target
/// or a word with no usable split the `=` still makes it undetermined.
fn glob_paths(w: &Word, read_only_arg: bool, home: Option<&str>) -> Vec<WordPath> {
    let eq = w
        .chars
        .iter()
        .skip(1)
        .position(|&(c, q)| c == '=' && !q)
        .map(|k| k + 1);
    let Some(k) = eq.filter(|_| read_only_arg) else {
        return vec![glob_word(&w.spelled, &w.chars, false)];
    };
    let mut out = vec![glob_word(&w.spelled, &w.chars, true)];
    let value = &w.chars[k + 1..];
    if value.iter().any(|&(c, q)| !q && "*?[".contains(c)) {
        out.push(glob_word(&w.spelled, value, false));
    } else {
        match expand_tilde(value, home) {
            Ok(p) if p.is_empty() => {}
            Ok(path) => out.push(WordPath::Literal {
                spelled: w.spelled.clone(),
                path,
            }),
            Err(why) => out.push(WordPath::Unresolvable {
                prefixes: Vec::new(),
                write: false,
                kind: Unres::Escaping,
                why: format!(
                    "the Bash word `{}` {why}, so the fde gate cannot resolve it to a path",
                    w.spelled
                ),
            }),
        }
    }
    out
}

/// The literal text of `chars`, with a leading unquoted `~` / `~/` expanded
/// to `home`. `Err` for `~user` and for `~` with `home` unset or empty.
fn expand_tilde(chars: &[(char, bool)], home: Option<&str>) -> Result<String, String> {
    let text: String = chars.iter().map(|&(c, _)| c).collect();
    if chars.first() != Some(&('~', false)) {
        return Ok(text);
    }
    let end = chars
        .iter()
        .position(|&(c, q)| c == '/' && !q)
        .unwrap_or(chars.len());
    if end != 1 {
        return Err("starts with a `~user` form".to_string());
    }
    match home {
        Some(h) if !h.is_empty() => {
            let rest: String = chars[1..].iter().map(|&(c, _)| c).collect();
            Ok(format!("{h}{rest}"))
        }
        _ => Err("starts with `~` and HOME is unset or empty".to_string()),
    }
}

/// The candidate fixed leading texts of an unresolvable word `w` (see
/// [`WordPath::Unresolvable`]): the text before the first expansion / glob
/// character, with a leading `~/` expanded to `home`; plus, for an unquoted
/// `=` inside that text, the part after the first `=` (an option value is a
/// further path candidate). An empty string means the leading part is
/// undetermined (the word starts with an expansion, `~user`, or `~` with no
/// usable `HOME`); an `=` that only comes after the first expansion adds one.
fn fixed_prefixes(w: &Word, home: Option<&str>) -> Vec<String> {
    let fixed = &w.chars[..w.fixed_len.min(w.chars.len())];
    let text = |cand: &[(char, bool)]| -> String {
        let chars = |c: &[(char, bool)]| c.iter().map(|&(ch, _)| ch).collect::<String>();
        match cand.first() {
            Some(&('~', false)) => match (cand.get(1), home) {
                (Some(&('/', _)), Some(h)) if !h.is_empty() => format!("{h}{}", chars(&cand[1..])),
                _ => String::new(),
            },
            _ => chars(cand),
        }
    };
    let mut out = vec![text(fixed)];
    match w
        .chars
        .iter()
        .skip(1)
        .position(|&(c, q)| c == '=' && !q)
        .map(|k| k + 1)
    {
        Some(k) if k < fixed.len() => out.push(text(&fixed[k + 1..])),
        Some(_) => out.push(String::new()),
        None => {}
    }
    out
}

/// Commands that run another command. Treated as write-capable, except that
/// `timeout` / `nice` / `time` in the shapes [`peel_wrapper`] recognizes are
/// classified by the command they wrap ([`command_writes`]).
const WRAPPERS: &[&str] = &[
    "sudo", "doas", "env", "command", "builtin", "exec", "nohup", "time", "nice", "ionice",
    "stdbuf", "timeout",
];
/// Shell keywords skipped when looking for the command word of a segment.
const KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "do", "while", "until", "!", "{",
];
/// Commands treated as write-capable (their arguments may be written, moved,
/// deleted, extracted or executed). `sed` unless [`sed_is_read_only`]. A
/// command not listed here is not thereby read-only: apart from `git`, `sed`
/// and the peeled wrappers, only a [`READ_ONLY_COMMANDS`] name is (see
/// `command_writes`).
const WRITERS: &[&str] = &[
    "touch", "cp", "rm", "mv", "tee", "dd", "ln", "mkdir", "rmdir", "truncate", "install", "chmod",
    "chown", "chgrp", "rsync", "scp", "unlink", "shred", "mkfifo", "mknod", "patch", "tar",
    "unzip", "zip", "gzip", "gunzip", "bzip2", "xz", "curl", "wget", "ed", "ex", "vi", "vim",
    "nano", "sh", "bash", "zsh", "dash", "ksh", "eval", "source", ".", "xargs", "find", "python",
    "python3", "perl", "ruby", "node", "php", "make", "cargo", "npm", "uniq", "sort", "split",
    "csplit",
];

/// For each simple command (segment) of `words`: may its arguments be
/// written? The command word is the first word that is not a redirect
/// target, an env assignment (`NAME=value`) or a shell keyword. An
/// unresolvable command word, a wrapper ([`WRAPPERS`]) or a [`WRITERS`] name
/// is write-capable; `sed` is unless its options and script can be shown to
/// only read ([`sed_is_read_only`]). A segment
/// with no command word has no entry (callers treat it as write-capable).
fn segment_writes(words: &[Word]) -> std::collections::HashMap<usize, bool> {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let is_assign = |w: &Word| {
        w.chars
            .iter()
            .position(|&(c, q)| c == '=' && !q)
            .is_some_and(|k| {
                k > 0
                    && w.chars[..k]
                        .iter()
                        .all(|&(c, q)| !q && (c.is_ascii_alphanumeric() || c == '_'))
            })
    };
    let mut out = std::collections::HashMap::new();
    let mut seg_words: std::collections::BTreeMap<usize, Vec<&Word>> = Default::default();
    for w in words.iter().filter(|w| w.redir == Redir::None) {
        seg_words.entry(w.seg).or_default().push(w);
    }
    for (seg, ws) in seg_words {
        let mut rest = ws.iter().copied().skip_while(|w| {
            w.expansion.is_none() && (is_assign(w) || KEYWORDS.contains(&literal(w).as_str()))
        });
        let Some(cmd) = rest.next() else { continue };
        let write = command_writes(cmd, rest.collect());
        out.insert(seg, write);
    }
    out
}

/// Statement keywords whose presence turns [`substitute_literal_assignments`] off:
/// an assignment inside a conditional or a loop may not have run.
const COMPOUND_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "while", "until", "for", "do", "done", "case", "esac",
    "select", "function",
];

/// Builtins / keywords that can assign `IFS` without spelling it contiguously (the name can
/// be computed: `declare $x$y=:`, `eval "I""FS=:"`, `source ./f`).
const IFS_CAPABLE_WORDS: &[&str] = &[
    "eval",
    "source",
    ".",
    "declare",
    "typeset",
    "export",
    "readonly",
    "local",
    "read",
    "mapfile",
    "readarray",
    "getopts",
    "let",
    "unset",
    "set",
    "shopt",
    "enable",
    "builtin",
    "command",
    "alias",
    "trap",
];

/// True when `command` may assign, unset, or otherwise modify `IFS` (fail-closed: when in
/// doubt, yes). Two layers. (1) [`scan_ifs_name`] runs on the command with every `'`, `"`
/// and `\` removed, so `I""FS`, `"I"FS`, `I\FS` and `'I'FS` read as `IFS`. (2) Any token
/// (split on whitespace and `;|&(){}<>` and backtick) equal to one of [`IFS_CAPABLE_WORDS`],
/// or `printf` together with a `-v` token, counts regardless of its arguments. Position-blind
/// by design: a false hit only leaves `$` words unresolved (denied), a miss is a fail-open.
fn touches_ifs(command: &str) -> bool {
    let plain: String = command
        .chars()
        .filter(|c| !matches!(c, '\'' | '"' | '\\'))
        .collect();
    if scan_ifs_name(&plain) {
        return true;
    }
    let toks: Vec<&str> = plain
        .split(|c: char| c.is_whitespace() || ";|&(){}<>`".contains(c))
        .filter(|t| !t.is_empty())
        .collect();
    toks.iter().any(|t| IFS_CAPABLE_WORDS.contains(t))
        || (toks.contains(&"printf") && toks.contains(&"-v"))
}

/// The contiguous-name scan: a bare word `IFS` (`IFS=:`, `export IFS`, `unset IFS`,
/// `local IFS`, ...) counts, as does `${IFS=..}` / `${IFS:=..}`; a plain read (`$IFS`,
/// `${IFS}`) does not. Expects quotes and backslashes already removed.
fn scan_ifs_name(command: &str) -> bool {
    let b = command.as_bytes();
    let mut from = 0;
    while let Some(off) = command[from..].find("IFS") {
        let i = from + off;
        from = i + 3;
        let before = if i == 0 { None } else { Some(b[i - 1] as char) };
        let after = b.get(i + 3).map(|&c| c as char);
        if before.is_some_and(is_word_char) || after.is_some_and(is_word_char) {
            continue; // part of a longer name
        }
        let braced = before == Some('{') && i >= 2 && b[i - 2] == b'$';
        if braced {
            if matches!(after, Some('=')) || command[i + 3..].starts_with(":=") {
                return true;
            }
            continue;
        }
        if before == Some('$') {
            continue; // `$IFS` read
        }
        return true;
    }
    false
}

fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Backlog fbb24df9: rewrite the two shapes whose `$NAME` uses the gate used to deny only
/// because the value was unknown, into text [`substitute_literal_assignments`] and the word
/// check can judge. Anything not matching exactly is returned unchanged (the `$` word then
/// stays unresolvable, i.e. denied): see [`expand_literal_for_loop`] and
/// [`neutralize_subst_assignments`].
fn neutralize_safe_expansions(command: &str) -> String {
    let expanded = expand_literal_for_loop(command);
    neutralize_subst_assignments(&expanded)
}

/// `for NAME in W1 W2..; do BODY; done` as the whole command, every `Wi` a plain literal
/// word ([`is_plain_value_char`]), BODY free of compound keywords and of any `NAME=`:
/// rewritten to `BODY[NAME=W1]; BODY[NAME=W2]; ...` so each iteration's words are judged
/// with the real value. Otherwise unchanged.
fn expand_literal_for_loop(command: &str) -> String {
    let unchanged = || command.to_string();
    let t = command.trim();
    let Some(rest) = t.strip_prefix("for ") else {
        return unchanged();
    };
    let Some(rest) = rest.strip_suffix("done") else {
        return unchanged();
    };
    let Some(split) = rest.find([';', '\n']) else {
        return unchanged();
    };
    let (head, tail) = rest.split_at(split);
    let mut hw = head.split_whitespace();
    let name = hw.next().unwrap_or("");
    let mut nc = name.chars();
    if !nc
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        || !nc.all(is_word_char)
        || hw.next() != Some("in")
    {
        return unchanged();
    }
    let words: Vec<&str> = hw.collect();
    if words.is_empty()
        || words.len() > 32
        || !words
            .iter()
            .all(|w| !w.is_empty() && w.chars().all(is_plain_value_char))
    {
        return unchanged();
    }
    let tail = tail.trim_start_matches([';', '\n', ' ', '\t']);
    let Some(body) = tail.strip_prefix("do") else {
        return unchanged();
    };
    if !body.starts_with([' ', '\t', '\n']) {
        return unchanged();
    }
    let body = body.trim().trim_end_matches([';', ' ', '\t', '\n']);
    if body.is_empty() || body.contains(['`', '\'', '"', '\\', '#']) {
        return unchanged();
    }
    let kw_hit = body
        .split(|c: char| c.is_whitespace() || ";&|()<>".contains(c))
        .any(|tok| COMPOUND_KEYWORDS.contains(&tok));
    let assigns_name = body.contains(&format!("{name}="));
    if kw_hit || assigns_name {
        return unchanged();
    }
    let mut out: Vec<String> = Vec::new();
    for w in words {
        out.push(replace_var_uses(body, name, w));
    }
    out.join("; ")
}

/// `body` with `$NAME` / `${NAME}` (identifier boundary respected) replaced by `value`.
fn replace_var_uses(body: &str, name: &str, value: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '$' {
            if chars.get(i + 1) == Some(&'{')
                && chars[i + 2..].starts_with(&n)
                && chars.get(i + 2 + n.len()) == Some(&'}')
            {
                out.push_str(value);
                i += 3 + n.len();
                continue;
            }
            if chars[i + 1..].starts_with(&n)
                && chars.get(i + 1 + n.len()).is_none_or(|&c| !is_word_char(c))
            {
                out.push_str(value);
                i += 1 + n.len();
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// The value a command-substitution assignment `NAME=$(INNER)` is rewritten to, when INNER
/// is one of the few commands whose output cannot name a path in the state dir: `echo ARG`
/// (one [`is_plain_value_char`] ARG: the value is exactly ARG), bare `date`, and
/// `git rev-parse [--short|--abbrev-ref] HEAD` (a hash / branch name: an opaque plain
/// token). `None` for everything else (`pwd`, `cat f`, `echo ~`, `echo $X`, pipelines...).
fn safe_subst_value(inner: &str) -> Option<String> {
    let toks: Vec<&str> = inner.split_whitespace().collect();
    match toks.as_slice() {
        ["echo", arg]
            if !arg.is_empty() && !arg.starts_with('-') && arg.chars().all(is_plain_value_char) =>
        {
            Some((*arg).to_string())
        }
        ["date"] => Some("datevalue".to_string()),
        ["git", "rev-parse", "HEAD"]
        | ["git", "rev-parse", "--short", "HEAD"]
        | ["git", "rev-parse", "--abbrev-ref", "HEAD"] => Some("gitvalue".to_string()),
        _ => None,
    }
}

/// Rewrite each `NAME=$(INNER)` whose INNER passes [`safe_subst_value`] (and holds no
/// `(`, `)`, `$`, backtick, quote, backslash, operator or glob character) to `NAME=VALUE`,
/// where the NAME starts the command or follows `;`, newline, `&&`, `||` or whitespace.
fn neutralize_subst_assignments(command: &str) -> String {
    let chars: Vec<char> = command.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < chars.len() {
        let at_word_start = i == 0 || chars[i - 1].is_whitespace() || ";&|".contains(chars[i - 1]);
        let len = chars[i..]
            .iter()
            .position(|&c| !is_word_char(c))
            .unwrap_or(0);
        if at_word_start
            && (chars[i].is_ascii_alphabetic() || chars[i] == '_')
            && len > 0
            && chars.get(i + len) == Some(&'=')
            && chars.get(i + len + 1) == Some(&'$')
            && chars.get(i + len + 2) == Some(&'(')
        {
            let inner_start = i + len + 3;
            if let Some(close) = chars[inner_start..].iter().position(|&c| c == ')') {
                let inner: String = chars[inner_start..inner_start + close].iter().collect();
                let clean = !inner.contains(|c: char| "($`'\"\\;&|<>*?[]{}~#".contains(c));
                let value = if clean {
                    safe_subst_value(&inner)
                } else {
                    None
                };
                if let Some(v) = value {
                    let name: String = chars[i..i + len].iter().collect();
                    out.push_str(&name);
                    out.push('=');
                    out.push_str(&v);
                    i = inner_start + close + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Characters a substitutable assignment value may consist of. No whitespace,
/// glob character, quote, backslash, `$`, backtick, `~`, `{` or operator, so
/// putting the value into the command text cannot change how the shell splits,
/// expands or globs the word it lands in.
fn is_plain_value_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "_./:@%+,=-".contains(c)
}

/// R6: the command text with later `$NAME` / `${NAME}` uses replaced by
/// `value` for a *standalone literal assignment statement* `NAME=value` (the
/// whole statement, not a prefix assignment of another command), so
/// `L=/tmp/x; echo hi > $L/f` is judged as `... > /tmp/x/f`.
///
/// Restrictive by construction; any doubt returns `command` unchanged (the `$`
/// word is then unresolvable as before):
/// * the text has a `(`, `)`, backtick, an unquoted `#` word start, a compound
///   keyword ([`COMPOUND_KEYWORDS`]) or an unterminated quote;
/// * statements are split on unquoted `;`, newline, `&&` and `||` only; the
///   assignment must be the whole statement, follow the start, `;`, newline or
///   `&&` (not `||`), and have a non-empty value of [`is_plain_value_char`]
///   characters (bare, `'..'` or `".."`);
/// * the identifier NAME may occur nowhere else than in that one assignment and
///   in plain `$NAME` / `${NAME}` uses (a reassignment, `for NAME`, `read NAME`,
///   `export NAME`, `${NAME:-x}`, `NAME+=`, a prefix assignment all switch it
///   off for NAME);
/// * only uses after the assignment statement are replaced.
///
/// Known limit: after `&&` the assignment runs only if the earlier command
/// succeeds; if it does not, `$NAME` takes whatever the environment had.
fn substitute_literal_assignments(command: &str) -> String {
    let bail = || command.to_string();
    if command.contains(['(', ')', '`']) {
        return bail();
    }
    let chars: Vec<char> = command.chars().collect();
    // Statements: (start, end, may_follow_assignment_start).
    let mut stmts: Vec<(usize, usize, bool)> = Vec::new();
    let (mut start, mut ok_before) = (0usize, true);
    let mut i = 0usize;
    let mut word_start = true;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\\' => {
                i += 2;
                word_start = false;
                continue;
            }
            '\'' | '"' => {
                i += 1;
                while i < chars.len() && chars[i] != c {
                    if c == '"' && chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
                if i >= chars.len() {
                    return bail();
                }
                i += 1;
                word_start = false;
                continue;
            }
            '#' if word_start => return bail(),
            ';' | '\n' => {
                stmts.push((start, i, ok_before));
                start = i + 1;
                ok_before = true;
                word_start = true;
                i += 1;
                continue;
            }
            '&' | '|' if chars.get(i + 1) == Some(&c) => {
                stmts.push((start, i, ok_before));
                start = i + 2;
                ok_before = c == '&';
                word_start = true;
                i += 2;
                continue;
            }
            _ => {}
        }
        word_start = c.is_whitespace() || "&|<>".contains(c);
        i += 1;
    }
    stmts.push((start, chars.len(), ok_before));
    if command
        .split(|c: char| c.is_whitespace() || ";&|".contains(c))
        .any(|w| COMPOUND_KEYWORDS.contains(&w))
    {
        return bail();
    }
    let is_word_char = |c: char| c.is_ascii_alphanumeric() || c == '_';
    // (name, value, statement start, statement end)
    let mut assigns: Vec<(String, String, usize, usize)> = Vec::new();
    for &(a, b, ok) in &stmts {
        if !ok {
            continue;
        }
        let text: String = chars[a..b].iter().collect();
        let t = text.trim();
        let Some((name, raw)) = t.split_once('=') else {
            continue;
        };
        let mut nc = name.chars();
        if !nc
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            || !nc.all(is_word_char)
        {
            continue;
        }
        let value = match raw.chars().next() {
            Some(q @ ('\'' | '"')) if raw.len() >= 2 && raw.ends_with(q) => &raw[1..raw.len() - 1],
            _ => raw,
        };
        if value.is_empty() || !value.chars().all(is_plain_value_char) {
            continue;
        }
        assigns.push((name.to_string(), value.to_string(), a, b));
    }
    // Replacements: (from, to, value) in char offsets.
    let mut reps: Vec<(usize, usize, String)> = Vec::new();
    for (name, value, a_start, a_end) in &assigns {
        let n: Vec<char> = name.chars().collect();
        let mut uses: Vec<(usize, usize)> = Vec::new();
        let (mut assign_seen, mut other) = (0usize, false);
        let mut j = 0usize;
        while j + n.len() <= chars.len() {
            let boundary_ok = (j == 0 || !is_word_char(chars[j - 1]))
                && chars.get(j + n.len()).is_none_or(|&c| !is_word_char(c));
            if chars[j..j + n.len()] != n[..] || !boundary_ok {
                j += 1;
                continue;
            }
            let after = chars.get(j + n.len()).copied();
            if j >= 1 && chars[j - 1] == '$' {
                uses.push((j - 1, j + n.len()));
            } else if j >= 2 && chars[j - 1] == '{' && chars[j - 2] == '$' && after == Some('}') {
                uses.push((j - 2, j + n.len() + 1));
            } else if after == Some('=') && j >= *a_start && j < *a_end {
                assign_seen += 1;
            } else {
                other = true;
            }
            j += n.len();
        }
        if other || assign_seen != 1 {
            continue;
        }
        for (from, to) in uses {
            if from >= *a_end {
                reps.push((from, to, value.clone()));
            }
        }
    }
    if reps.is_empty() {
        return bail();
    }
    reps.sort_by_key(|r| r.0);
    let mut out = String::new();
    let mut at = 0usize;
    for (from, to, v) in reps {
        if from < at {
            return bail();
        }
        out.extend(&chars[at..from]);
        out.push_str(&v);
        at = to;
    }
    out.extend(&chars[at..]);
    out
}

/// Whether the command whose program word is `cmd` (arguments `rest`) is
/// write-capable: see [`WRITERS`], [`WRAPPERS`], [`git_writes`] and `sed`. Any
/// other name is write-capable unless it is in [`READ_ONLY_COMMANDS`] (an
/// unknown command cannot be shown read-only). An unresolvable program word is
/// write-capable. A wrapper is peeled (its own
/// options and operands skipped, then the wrapped command classified the same
/// way) only for `timeout`, `nice` and `time` in the option shapes listed in
/// [`peel_wrapper`]; every other wrapper, and any wrapper form not
/// recognized, is write-capable (restrictive side: the wrapped command
/// cannot be shown read-only).
/// Allowlist for `sed` / `gsed` (68d3f381): true only when the options and the
/// script of `args` (the words after `sed`) can be shown to only read. Anything
/// else is write-capable. All of the following must hold:
///
/// - every word starting with `-`, every word before the last script word and
///   every script word has no expansion or glob; no word is `--` or `-`;
/// - an option is a cluster of `n E r s z u`, a lone `-e` (the next word is a
///   script), or one of [`SED_READ_ONLY_LONG`] spelled exactly;
/// - the script words (the `-e` values, else the first non-option word) exist
///   and hold none of the characters `w`, `W`, `e`.
///
/// The script is not parsed, so some read-only scripts are refused. Input file
/// words after the script may hold expansions: an unquoted one can split into
/// options at run time, which this does not detect (backlog 912ff647).
fn sed_is_read_only(args: &[&Word]) -> bool {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let plain = |w: &Word| w.expansion.is_none() && !w.glob;
    let mut e_scripts: Vec<usize> = Vec::new();
    let mut operands: Vec<usize> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let t = literal(args[i]);
        if t == "-" || t == "--" {
            return false;
        }
        if !t.starts_with('-') {
            operands.push(i);
        } else if !plain(args[i]) {
            return false;
        } else if t == "-e" {
            i += 1;
            match args.get(i) {
                Some(&v) if !matches!(literal(v).as_str(), "-" | "--") => e_scripts.push(i),
                _ => return false,
            }
        } else if t.starts_with("--") {
            if !SED_READ_ONLY_LONG.contains(&t.as_str()) {
                return false;
            }
        } else if !t.chars().skip(1).all(|c| "nErszu".contains(c)) {
            return false;
        }
        i += 1;
    }
    let scripts = if e_scripts.is_empty() {
        operands.iter().take(1).copied().collect()
    } else {
        e_scripts
    };
    let Some(&last) = scripts.last() else {
        return false;
    };
    operands
        .iter()
        .take_while(|&&j| j < last)
        .all(|&j| plain(args[j]))
        && scripts
            .iter()
            .all(|&j| plain(args[j]) && !literal(args[j]).contains(['w', 'W', 'e']))
}

/// The long `sed` options [`sed_is_read_only`] accepts (no abbreviations).
const SED_READ_ONLY_LONG: &[&str] = &[
    "--quiet",
    "--silent",
    "--regexp-extended",
    "--posix",
    "--null-data",
    "--separate",
    "--unbuffered",
];

fn command_writes(cmd: &Word, rest: Vec<&Word>) -> bool {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    if cmd.expansion.is_some() {
        return true;
    }
    let lit = literal(cmd);
    let name = lit.rsplit('/').next().unwrap_or("");
    if WRAPPERS.contains(&name) {
        return match peel_wrapper(name, &rest) {
            Some((inner, inner_rest)) => command_writes(inner, inner_rest.to_vec()),
            None => true,
        };
    }
    if WRITERS.contains(&name) {
        true
    } else if name == "git" {
        git_writes(rest)
    } else if name == "sed" || name == "gsed" {
        !sed_is_read_only(&rest)
    } else {
        !READ_ONLY_COMMANDS.contains(&name)
    }
}

/// The wrapped command of a `timeout` / `nice` / `time` invocation (`args` =
/// the words after the wrapper): `(program word, its arguments)`. `None` when
/// the wrapper is another one, an option / operand is not one of the shapes
/// below, a skipped word has an expansion or glob, or there is no wrapped
/// command. Recognized: `timeout [-v|--verbose|--foreground|--preserve-status]
/// [-s SIG|--signal=SIG|--signal SIG] [-k DUR|--kill-after=DUR|--kill-after DUR]
/// DURATION CMD...`; `nice [-n N|--adjustment=N|-N] CMD...`; `time [-p] CMD...`.
fn peel_wrapper<'a>(name: &str, args: &'a [&'a Word]) -> Option<(&'a Word, &'a [&'a Word])> {
    let lit = |w: &Word| -> Option<String> {
        (w.expansion.is_none() && !w.glob).then(|| w.chars.iter().map(|&(c, _)| c).collect())
    };
    let mut i = 0;
    match name {
        "timeout" => {
            loop {
                let t = lit(args.get(i)?)?;
                match t.as_str() {
                    "-v" | "--verbose" | "--foreground" | "--preserve-status" => i += 1,
                    "-s" | "--signal" | "-k" | "--kill-after" => {
                        lit(args.get(i + 1)?)?;
                        i += 2;
                    }
                    t if t.starts_with("--signal=") || t.starts_with("--kill-after=") => i += 1,
                    t if t.starts_with('-') => return None,
                    _ => break,
                }
            }
            // The DURATION operand.
            lit(args.get(i)?)?;
            i += 1;
        }
        "nice" => loop {
            let t = lit(args.get(i)?)?;
            match t.as_str() {
                "-n" | "--adjustment" => {
                    lit(args.get(i + 1)?)?;
                    i += 2;
                }
                t if t.starts_with("--adjustment=") => i += 1,
                t if t.len() > 1
                    && t.starts_with('-')
                    && t[1..].chars().all(|c| c.is_ascii_digit()) =>
                {
                    i += 1
                }
                t if t.starts_with('-') => return None,
                _ => break,
            }
        },
        "time" => {
            if lit(args.get(i)?)? == "-p" {
                i += 1;
            }
        }
        _ => return None,
    }
    let inner = *args.get(i)?;
    Some((inner, &args[i + 1..]))
}

/// Whether a `git` invocation (`args` = the words after `git`) is
/// write-capable. Only an allowlist of read subcommands is read-only. Before
/// the subcommand, only two global options are skipped: `--no-pager` and
/// `-C <path>` where the path word is a literal (no expansion / glob; the
/// path itself is still judged as a path word). Any other leading option
/// (`-c`, `--git-dir`, `--work-tree`, `-p`, ...), a `-C` without a literal
/// path, a subcommand word that cannot be resolved, a subcommand not listed,
/// and read subcommands given an output / pager-exec option are all treated as
/// write-capable (restrictive side: the form cannot be shown read-only).
fn git_writes(args: Vec<&Word>) -> bool {
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let mut args = args.as_slice();
    loop {
        match args {
            [first, rest @ ..] if first.expansion.is_none() && !first.glob => {
                match literal(first).as_str() {
                    "--no-pager" => args = rest,
                    "-C" => match rest.split_first() {
                        Some((path, after)) if path.expansion.is_none() && !path.glob => {
                            args = after;
                        }
                        _ => return true,
                    },
                    _ => break,
                }
            }
            _ => break,
        }
    }
    let Some((sub, rest)) = args.split_first() else {
        return true;
    };
    if sub.expansion.is_some() || sub.glob {
        return true;
    }
    let sub = literal(sub);
    const READ_SUBS: &[&str] = &[
        "log",
        "show",
        "diff",
        "status",
        "rev-parse",
        "rev-list",
        "blame",
        "ls-files",
        "grep",
        "cat-file",
        "merge-base",
    ];
    let rest: Vec<String> = rest.iter().map(|w| literal(w)).collect();
    if READ_SUBS.contains(&sub.as_str()) {
        return rest.iter().any(|t| {
            t.starts_with("--output")
                || t.starts_with("--open-files-in-pager")
                || (t.starts_with("-O") && !t.starts_with("--"))
        });
    }
    if sub == "branch" {
        const LIST_FLAGS: &[&str] = &[
            "-l",
            "--list",
            "-a",
            "--all",
            "-r",
            "--remotes",
            "-v",
            "-vv",
            "--verbose",
            "--show-current",
            "--contains",
            "--no-contains",
            "--merged",
            "--no-merged",
            "--points-at",
            "--color",
            "--no-color",
            "--column",
            "--no-column",
        ];
        let is_list_flag = |t: &str| {
            LIST_FLAGS.contains(&t) || t.starts_with("--format=") || t.starts_with("--sort=")
        };
        let selects_list = rest.iter().any(|t| {
            matches!(
                t.as_str(),
                "-l" | "--list"
                    | "--contains"
                    | "--no-contains"
                    | "--merged"
                    | "--no-merged"
                    | "--points-at"
            )
        });
        if rest.iter().any(|t| t.starts_with('-') && !is_list_flag(t)) {
            return true;
        }
        let has_positional = rest.iter().any(|t| !t.starts_with('-'));
        return has_positional && !selects_list;
    }
    true
}

/// Commands that only read their file arguments (an allowlist deliberately
/// smaller than "not in [`WRITERS`]": `sed` / `awk` can write, so they are
/// absent).
///
/// [`READ_ONLY_COMMANDS`] contains every name here except `file`.
const READERS: &[&str] = &[
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "stat",
    "file",
    "du",
    "grep",
    "diff",
    "cmp",
    "readlink",
    "realpath",
    "md5sum",
    "sha256sum",
];

/// The names `command_writes` classifies as not writing: commands taken to have
/// no means of writing to a file argument, including the shell builtins that only
/// change shell state (`export`, `pushd`, `popd`, `set`, `unset`, `local`,
/// `read`, `exit`, `:`). The list is a judgment about each name, not a proof
/// that a call changes nothing: the builtins change variables, options or the
/// cwd, which can change what a later command does, and an output redirect on
/// any of these names writes its target (redirects are judged separately, not by
/// this list). The unknown-cwd rule builds `NOPATH_COMMANDS` (`cwd.rs`) from
/// every entry here plus build / run tools; `cargo`, `npm` and `python3` calls
/// that name an output path (`--target-dir`, `--prefix`, `-C`, `-m venv`, ...)
/// are not exempt there, and the forms that still are while writing a named path
/// (`cargo -C`, `python3 -m pip --target`, `export CARGO_TARGET_DIR=d && cargo
/// build`, ...) are listed on `NOPATH_COMMANDS`. Every other name (apart from `git`, `sed` and
/// the peeled wrappers) is write-capable. This is [`READERS`] without `file`
/// (`file -C` writes a `.mgc` into the cwd), plus commands that only print,
/// test or filter. A command that can write through an option or a program
/// (`awk`, `sort`, `uniq`, `split`, `tee`, ...) does not belong here.
const READ_ONLY_COMMANDS: &[&str] = &[
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "stat",
    "du",
    "grep",
    "diff",
    "cmp",
    "readlink",
    "realpath",
    "md5sum",
    "sha256sum",
    "echo",
    "printf",
    "true",
    "false",
    "test",
    "[",
    "pwd",
    "basename",
    "dirname",
    "date",
    "sleep",
    "seq",
    "id",
    "whoami",
    "uname",
    "which",
    "type",
    "cut",
    "tr",
    "jq",
    "cd",
    "export",
    "pushd",
    "popd",
    "set",
    "unset",
    "local",
    "read",
    "exit",
    ":",
];

/// The simple commands of `command` as lists of words with quotes and
/// backslashes removed, in order. A word that contains an expansion
/// (`$`, backtick, unquoted `{`) or an unquoted glob is `None` (it cannot be
/// resolved); redirect targets are not words of the command. `None` overall
/// when the command does not lex (unterminated quote): the caller must not
/// read that as "no command".
pub fn simple_commands(command: &str) -> Option<Vec<Vec<Option<String>>>> {
    let words = lex(command).ok()?;
    let mut out: Vec<Vec<Option<String>>> = Vec::new();
    let mut last_seg: Option<usize> = None;
    for w in &words {
        if w.redir != Redir::None {
            continue;
        }
        if last_seg != Some(w.seg) {
            out.push(Vec::new());
            last_seg = Some(w.seg);
        }
        let resolved = if w.expansion.is_some() || w.glob {
            None
        } else {
            Some(w.chars.iter().map(|&(c, _)| c).collect::<String>())
        };
        if let Some(cur) = out.last_mut() {
            cur.push(resolved);
        }
    }
    Some(out)
}

/// Whether `command` can be shown to write nothing: it lexes, has no
/// expansion / glob / output redirect, and every simple command is a
/// [`READERS`] name that [`segment_writes`] does not classify as
/// write-capable. Anything undetermined (unterminated quote, a segment with
/// no command word, an unknown command) is `false`, i.e. not read-only.
pub fn read_only_command(command: &str) -> bool {
    let Ok(words) = lex(command) else {
        return false;
    };
    if words.is_empty()
        || words
            .iter()
            .any(|w| w.expansion.is_some() || w.glob || w.redir == Redir::Out)
    {
        return false;
    }
    let writes = segment_writes(&words);
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let mut seg_first: std::collections::BTreeMap<usize, &Word> = Default::default();
    for w in words.iter().filter(|w| w.redir == Redir::None) {
        seg_first.entry(w.seg).or_insert(w);
    }
    if words.iter().any(|w| !seg_first.contains_key(&w.seg)) {
        return false;
    }
    seg_first.iter().all(|(seg, w)| {
        let lit = literal(w);
        let name = lit.rsplit('/').next().unwrap_or("");
        // `cd` writes nothing; it only places the readers after it (the area
        // checks resolve the words it names, so `cd <area> && cat f` is a read).
        writes.get(seg) == Some(&false) && (READERS.contains(&name) || name == "cd")
    })
}

/// Per-subcommand allowlist of the `git` forms that
/// [`read_only_for_unratified`] accepts for an unratified target:
/// `(subcommand, allowed options, required options)`. Exact spellings only: an
/// abbreviation (`--out=`), a value-carrying form or an unknown option is not
/// on the list. `-n` is accepted only when the next word is all digits.
/// A subcommand not listed here (`status`, `diff`, `show`, `blame`, `grep`,
/// `ls-files`, `ls-tree`, `show-ref`, `tag`, `branch`, ...) is refused: observed
/// with real git, `ls-files` starts `core.fsmonitor` and `log` starts the gpg
/// program of `log.showSignature` (both from `.git/config`), and
/// `status` / `diff` / `show` / `blame` / `grep` can run `core.fsmonitor`,
/// `diff.external` or textconv drivers or refresh the index. Hence `log` must
/// carry `--no-show-signature`, and the diff-machinery options (`-p`,
/// `--stat`, `--name-only`, `-S`, `-G`, `--follow`, ...) are not on the list.
const GIT_UNRATIFIED_ALLOWLIST: &[(&str, &[&str], &[&str])] = &[
    (
        "log",
        &[
            "--no-show-signature",
            "--oneline",
            "--graph",
            "--decorate",
            "--no-decorate",
            "--abbrev-commit",
            "--no-color",
            "--no-merges",
            "--merges",
            "--first-parent",
            "--reverse",
            "-n",
            "--",
        ],
        &["--no-show-signature"],
    ),
    ("rev-parse", &["--"], &[]),
    ("merge-base", &["--"], &[]),
    (
        "rev-list",
        &[
            "--no-merges",
            "--merges",
            "--first-parent",
            "--reverse",
            "-n",
            "--",
        ],
        &[],
    ),
    ("cat-file", &["-p", "-t", "-s"], &[]),
];

/// Whether the `git` words after the subcommand fit [`GIT_UNRATIFIED_ALLOWLIST`].
fn git_args_allowed(sub: &str, args: &[String]) -> bool {
    let Some((_, allowed, required)) = GIT_UNRATIFIED_ALLOWLIST.iter().find(|e| e.0 == sub) else {
        return false;
    };
    let mut i = 0;
    while i < args.len() {
        let t = args[i].as_str();
        if t.starts_with('-') {
            if !allowed.contains(&t) {
                return false;
            }
            if t == "-n" {
                // The value must be a bare number; missing or other is undetermined.
                match args.get(i + 1) {
                    Some(v) if !v.is_empty() && v.chars().all(|c| c.is_ascii_digit()) => i += 1,
                    _ => return false,
                }
            }
        }
        i += 1;
    }
    required.iter().all(|r| args.iter().any(|a| a == r))
}

/// A stricter read-only judgment than [`read_only_command`], used only for a
/// call that touches a registered but unratified target (nothing there may be
/// executed or written before the spec is ratified). Every simple command must
/// be judged read-only by the same machinery as [`read_only_command`]
/// ([`READERS`] + [`segment_writes`]; `git` is accepted too, but only when
/// [`git_writes`] says it is not write-capable) and additionally: (a) no
/// environment-variable assignment prefix, (b) the command word is a bare name
/// (no `/`), (c) it is not `file` (its `-C` / `-m` options compile / load magic
/// files), (d) a `git` command is accepted only when its subcommand is in
/// [`GIT_UNRATIFIED_ALLOWLIST`] and its options fit that entry (see
/// [`git_args_allowed`]; an undeterminable subcommand is refused). A lexical error, an expansion / glob word, a redirect of
/// either direction, an unknown command or a segment without a command word is `false`
/// (cannot be shown read-only: the restrictive side).
pub fn read_only_for_unratified(command: &str) -> bool {
    let Ok(words) = lex(command) else {
        return false;
    };
    if words.is_empty()
        || words
            .iter()
            .any(|w| w.expansion.is_some() || w.glob || w.redir != Redir::None)
    {
        return false;
    }
    let writes = segment_writes(&words);
    let literal = |w: &Word| w.chars.iter().map(|&(c, _)| c).collect::<String>();
    let mut segs: std::collections::BTreeMap<usize, Vec<&Word>> = Default::default();
    for w in words.iter().filter(|w| w.redir == Redir::None) {
        segs.entry(w.seg).or_default().push(w);
    }
    if words.iter().any(|w| !segs.contains_key(&w.seg)) {
        return false;
    }
    segs.iter().all(|(seg, ws)| {
        let name = literal(ws[0]);
        if writes.get(seg) != Some(&false) || name.contains('/') || name.contains('=') {
            return false;
        }
        if name == "git" {
            let mut i = 1;
            while i < ws.len() {
                match literal(ws[i]).as_str() {
                    "--no-pager" => i += 1,
                    "-C" => i += 2,
                    _ => break,
                }
            }
            // `ws[i]` is the subcommand (git_writes already required it).
            let Some(sub) = ws.get(i).map(|w| literal(w)) else {
                return false;
            };
            let args: Vec<String> = ws.iter().skip(i + 1).map(|w| literal(w)).collect();
            return git_args_allowed(&sub, &args);
        }
        name != "file" && READERS.contains(&name.as_str())
    })
}

/// Split `command` into words. `Err(partial)` on an unterminated quote, with
/// the text from the start of the unterminated word to the end.
fn lex(command: &str) -> Result<Vec<Word>, String> {
    struct Cur {
        start: usize,
        chars: Vec<(char, bool)>,
        expansion: Option<char>,
        glob: bool,
        /// `chars.len()` when the first expansion / unquoted glob char came.
        fixed_len: Option<usize>,
        seg: usize,
        redir: Redir,
        dup: bool,
        pipe_from: Option<usize>,
        lt: u8,
        active: Vec<usize>,
    }
    fn finish(words: &mut Vec<Word>, cur: Option<Cur>, command: &str, end: usize) {
        if let Some(c) = cur {
            if c.chars.is_empty() && c.expansion.is_none() {
                return;
            }
            let n = c.chars.len();
            words.push(Word {
                spelled: command[c.start..end].to_string(),
                chars: c.chars,
                expansion: c.expansion,
                glob: c.glob,
                fixed_len: c.fixed_len.unwrap_or(n),
                seg: c.seg,
                redir: c.redir,
                dup: c.dup,
                pipe_from: c.pipe_from,
                lt: c.lt,
                active: c.active,
            });
        }
    }
    let mut words = Vec::new();
    let mut cur: Option<Cur> = None;
    let mut seg = 0usize;
    let mut pending = Redir::None;
    // The previous character was an unquoted `>` / `<` (so a directly
    // following `&` / `|` belongs to the redirect: `>&2`, `>|f`).
    let mut after_redir_op = false;
    let mut dup_pending = false;
    // R34-1: `|` tracking (`pipe_from` = left segment of the pipe being parsed) and the run
    // length of `<` (`<`, `<<`, `<<<`) that introduced the next word.
    let mut pipe_from: Option<usize> = None;
    let mut prev_op: Option<char> = None;
    let (mut prev_lt, mut lt_run, mut pending_lt) = (false, 0u8, 0u8);
    let mut it = command.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c.is_whitespace() || ";&|()<>".contains(c) {
            finish(&mut words, cur.take(), command, i);
            let was_redir_op = std::mem::replace(&mut after_redir_op, false);
            dup_pending = false;
            let adjacent_lt = std::mem::replace(&mut prev_lt, c == '<');
            if !";&|()\n".contains(c) && c != '<' && !c.is_whitespace() {
                pending_lt = 0;
            }
            if ";&|()\n".contains(c) && !(was_redir_op && matches!(c, '&' | '|')) {
                let keep = c == '\n' && prev_op == Some('|');
                match (c, prev_op) {
                    _ if keep => {}
                    ('|', Some('|')) => pipe_from = None,
                    ('|', _) => pipe_from = Some(seg),
                    ('&', Some('|')) => {}
                    _ => pipe_from = None,
                }
                prev_op = Some(c);
                pending_lt = 0;
            }
            match c {
                '>' => {
                    pending = Redir::Out;
                    after_redir_op = true;
                }
                '<' => {
                    pending = Redir::In;
                    after_redir_op = true;
                    lt_run = if adjacent_lt {
                        lt_run.saturating_add(1)
                    } else {
                        1
                    };
                    pending_lt = lt_run;
                }
                '&' | '|' if was_redir_op => dup_pending = c == '&' && pending != Redir::None,
                ';' | '&' | '|' | '(' | ')' | '\n' => {
                    seg += 1;
                    pending = Redir::None;
                }
                _ => {}
            }
            continue;
        }
        after_redir_op = false;
        prev_lt = false;
        prev_op = None;
        let w = cur.get_or_insert_with(|| Cur {
            start: i,
            chars: Vec::new(),
            expansion: None,
            glob: false,
            fixed_len: None,
            seg,
            redir: std::mem::replace(&mut pending, Redir::None),
            dup: std::mem::replace(&mut dup_pending, false),
            pipe_from,
            lt: std::mem::take(&mut pending_lt),
            active: Vec::new(),
        });
        match c {
            '\'' => loop {
                match it.next() {
                    Some((_, '\'')) => break,
                    Some((_, ch)) => w.chars.push((ch, true)),
                    None => return Err(command[w.start..].to_string()),
                }
            },
            '"' => loop {
                match it.next() {
                    Some((_, '"')) => break,
                    Some((_, '\\')) => match it.peek() {
                        Some(&(_, n)) if "$`\"\\\n".contains(n) => {
                            it.next();
                            if n != '\n' {
                                w.chars.push((n, true));
                            }
                        }
                        _ => w.chars.push(('\\', true)),
                    },
                    Some((_, ch)) => {
                        if ch == '$' || ch == '`' {
                            w.expansion.get_or_insert(ch);
                            w.fixed_len.get_or_insert(w.chars.len());
                            w.active.push(w.chars.len());
                        }
                        w.chars.push((ch, true));
                    }
                    None => return Err(command[w.start..].to_string()),
                }
            },
            '\\' => match it.next() {
                Some((_, '\n')) => {}
                Some((_, n)) => w.chars.push((n, true)),
                None => {
                    w.expansion.get_or_insert('\\');
                    w.fixed_len.get_or_insert(w.chars.len());
                }
            },
            _ => {
                if "$`{".contains(c) {
                    w.expansion.get_or_insert(c);
                    w.fixed_len.get_or_insert(w.chars.len());
                    if c != '{' {
                        w.active.push(w.chars.len());
                    }
                } else if "*?[".contains(c) {
                    w.glob = true;
                    w.fixed_len.get_or_insert(w.chars.len());
                }
                w.chars.push((c, false));
            }
        }
    }
    finish(&mut words, cur.take(), command, command.len());
    Ok(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lits(cmd: &str) -> Vec<String> {
        word_paths(cmd, Some("/h"))
            .into_iter()
            .map(|w| match w {
                WordPath::Literal { path, .. } => path,
                WordPath::Unresolvable { why, .. } => format!("!{why}"),
                WordPath::Glob { pattern, .. } => format!("glob:{pattern}"),
            })
            .collect()
    }

    #[test]
    fn splits_operators_quotes_and_escapes() {
        assert_eq!(lits("echo hi>proj/x"), ["echo", "hi", "proj/x"]);
        assert_eq!(lits("echo hi 2>proj/x"), ["echo", "hi", "2", "proj/x"]);
        assert_eq!(lits("echo 'a b' \"c d\""), ["echo", "a b", "c d"]);
        assert_eq!(lits("touch pr\\oj/x"), ["touch", "proj/x"]);
        assert_eq!(lits("ls '*'"), ["ls", "*"]);
        assert_eq!(lits("ls ~/x ~"), ["ls", "/h/x", "/h"]);
        assert_eq!(lits("FOO=proj/x true"), ["FOO=proj/x", "proj/x", "true"]);
    }

    #[test]
    fn unresolvable_words() {
        for cmd in [
            "echo $HOME",
            "echo \"$HOME\"",
            "echo `pwd`",
            "echo {a,b}",
            "ls ~root",
            "echo 'abc",
            "echo \"abc",
            "echo x\\",
        ] {
            assert!(
                lits(cmd).iter().any(|w| w.starts_with('!')),
                "{cmd:?} must have an unresolvable word"
            );
        }
        assert!(word_paths("ls ~/", None)
            .iter()
            .any(|w| matches!(w, WordPath::Unresolvable { .. })));
        assert!(word_paths("ls ~/", Some(""))
            .iter()
            .any(|w| matches!(w, WordPath::Unresolvable { .. })));
    }
}
