//! The literal scan of an interpreter's program string (docs/specs/blastguard-policy.md section 3:
//! 「interpreter のプログラム文字列（`python3 -c`、`awk`、`ruby -e`、`node -e` 等）は文字列を字面の
//! まま検査し、§2 のパスが含まれていれば Deny。構文解析はしない」).
//!
//! `perl -e`, `ruby -e`, `node -e`, `awk` and `python -c` programs are read as text: a path inside
//! a system directory ([`crate::scope::is_inside_system_dir`]) is a Deny when the program also
//! spells a verb of `rules/complex_forms.toml` `program_verbs` (deletion, writing, execution,
//! dynamic execution; user ruling 2026-12-11). A path alone is Allow. Only the program is read --
//! never the arguments of a script.
//!
//! DOES NOT PROVE: anything about a program held in a file (`perl script.pl`), only the program
//! text on the command line.

use crate::model::Decision;

/// Characters a path token is made of.
fn is_path_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+' | '@' | '%' | '~' | ',')
}

/// Whether the shell expands the program text before the interpreter reads it (spec bg-b0828560 R1).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::detect) enum Expansion {
    /// Not established (the default). Nothing is excluded: the restrictive side.
    Unknown,
    /// Established by the caller ([`heredoc_text_is_unexpanded`]): no shell expands the text.
    NotExpanded,
}

/// The plugin variable whose `${...}` spelling (and nothing else) is not read as a path start.
const PLUGIN_ROOT_VAR: &str = "${CLAUDE_PLUGIN_ROOT}";

/// Calls that start a shell or expand variables inside a python program (R1 condition 3).
/// A substring approximation; a hit means the exclusion is NOT applied.
const SHELL_OR_EXPANDING_CALLS: &[&str] = &[
    "os.system",
    "os.popen",
    "os.spawn",
    "shell=True",
    "os.path.expandvars",
    "os.environ",
    "os.getenv",
    "subprocess",
    "pty.spawn",
    "pexpect",
    "commands.",
    "Template",
    "substitute",
];

/// R1 condition (3): the program holds none of [`SHELL_OR_EXPANDING_CALLS`].
fn program_has_no_shell_or_expansion(program: &str) -> bool {
    !SHELL_OR_EXPANDING_CALLS.iter().any(|c| program.contains(c))
}

/// R1 condition (4): no `..` path element in `token`.
fn token_has_no_dotdot(token: &str) -> bool {
    token.split('/').all(|c| c != "..")
}

/// R1 condition (2a): the here-document delimiter is quoted (`<<'EOF'`, `<<"EOF"`), so the shell does
/// not expand the body, and `without_body` holds exactly one here-document opener (a second opener
/// or a here-string `<<<` makes the count differ: not established).
fn heredoc_delimiter_is_quoted(without_body: &str) -> bool {
    without_body.matches("<<").count() == 1
        && crate::detect::heredoc::here_document_delimiter_is_quoted(without_body)
}

/// R1 condition (2b): the python invocation is at the top level of the Bash line: not inside another
/// detect layer (`depth == 0`) and no shell-string / shell-input word anywhere outside the body.
fn invocation_is_top_level(without_body: &str, after: &str, depth: usize) -> bool {
    const NESTING_WORDS: &[&str] = &[
        "bash", "sh", "zsh", "dash", "ksh", "ssh", "eval", "source", "exec", "xargs", "sudo", "su",
        "env", "nohup", "timeout", ".",
    ];
    if depth != 0 {
        return false;
    }
    let text = format!("{without_body}\n{after}");
    if text.contains("<(") || text.contains("$(") || text.contains('`') {
        return false;
    }
    !text
        .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '/' | '.')))
        .any(|w| {
            NESTING_WORDS.contains(&w)
                || w.rsplit('/')
                    .next()
                    .is_some_and(|b| NESTING_WORDS.contains(&b) && b != ".")
        })
}

/// [`Expansion::NotExpanded`] when R1 conditions (2a) and (2b) hold for a here-document python
/// reader, else [`Expansion::Unknown`]. Conditions (1), (3), (4) are judged by [`judge_program_in`].
pub(in crate::detect) fn heredoc_text_is_unexpanded(
    without_body: &str,
    after: &str,
    depth: usize,
) -> Expansion {
    if heredoc_delimiter_is_quoted(without_body)
        && invocation_is_top_level(without_body, after, depth)
    {
        Expansion::NotExpanded
    } else {
        Expansion::Unknown
    }
}

/// The system-directory path spelled in `program`, if any.
fn system_path_in(program: &str) -> Option<String> {
    system_path_in_with(program, false)
}

/// As [`system_path_in`]; with `skip_plugin_root`, a `/...` directly after the literal
/// `${CLAUDE_PLUGIN_ROOT}` (no `..` element) does not start a path token.
fn system_path_in_with(program: &str, skip_plugin_root: bool) -> Option<String> {
    let chars: Vec<char> = program.chars().collect();
    let var: Vec<char> = PLUGIN_ROOT_VAR.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        // A `/` right after a parameter-expansion default operator (`:-` `:=` `:+` `:?`) also
        // starts a token: `${X:-/bin}` spells the path `/bin` although `-` is a path char.
        let after_expansion_op =
            i >= 2 && chars[i - 2] == ':' && matches!(chars[i - 1], '-' | '=' | '+' | '?');
        let starts_token =
            chars[i] == '/' && (i == 0 || !is_path_char(chars[i - 1]) || after_expansion_op);
        if !starts_token {
            i += 1;
            continue;
        }
        let end = (i..chars.len())
            .find(|&j| !is_path_char(chars[j]))
            .unwrap_or(chars.len());
        let token: String = chars[i..end].iter().collect();
        let after_var = i >= var.len()
            && chars[i - var.len()..i] == var[..]
            && (i == var.len() || !matches!(chars[i - var.len() - 1], '$' | '{'));
        if skip_plugin_root && after_var && token_has_no_dotdot(&token) {
            i = end.max(i + 1);
            continue;
        }
        if token.len() > 1 && crate::scope::is_inside_system_dir(&token) {
            return Some(token);
        }
        i = end.max(i + 1);
    }
    None
}

/// The Deny for a program text that spells a system-directory path and a verb.
pub(in crate::detect) fn judge_program(lang: &str, program: &str) -> Option<Decision> {
    judge_program_in(lang, program, Expansion::Unknown)
}

/// As [`judge_program`]. The plugin-root exclusion applies only when the language is python (1),
/// `expansion` is [`Expansion::NotExpanded`] (2), and (3) and (4) hold; otherwise it is not applied.
pub(in crate::detect) fn judge_program_in(
    lang: &str,
    program: &str,
    expansion: Expansion,
) -> Option<Decision> {
    let skip = lang == "python"
        && expansion == Expansion::NotExpanded
        && program_has_no_shell_or_expansion(program);
    let path = if skip {
        system_path_in_with(program, true)
    } else {
        system_path_in(program)
    }?;
    if !crate::detect::program_has_verb(program) {
        return None;
    }

    Some(super::shell_calls::system_path_call_in(format!(
        "the {lang} program text names the system path `{path}` (literal scan, policy section 3)"
    )))
}

/// How an interpreter's command-line options are read for its inline program.
struct Options {
    /// Cluster letters that start the inline program (`e`, `E`, node's `p`).
    eval: &'static [char],
    /// Cluster letters whose argument is the rest of the cluster (`-Mstrict`, `-rdate`, `-i.bak`).
    attached: &'static [char],
    /// The subset of `attached` that takes the NEXT word when nothing follows in the cluster.
    separate: &'static [char],
    /// Long options that take the program (`--eval`).
    long_eval: &'static [&'static str],
    /// Long options that take a separate value (`--require`).
    long_value: &'static [&'static str],
}

/// The inline programs of `rest`: only options BEFORE the script name are read, so
/// `node app.js -p /etc/hosts` has none (the arguments of a script are not its program).
fn eval_programs<'a>(rest: &[&'a str], o: &Options) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if w == "--" || !w.starts_with('-') || w == "-" {
            break; // the script (or the first operand) ends the interpreter's own options
        }
        if let Some(l) = w.strip_prefix("--") {
            if let Some((name, value)) = l.split_once('=') {
                if o.long_eval.contains(&name) {
                    out.push(value);
                }
            } else if o.long_eval.contains(&l) {
                if let Some(next) = rest.get(i + 1) {
                    out.push(*next);
                }
                i += 1;
            } else if o.long_value.contains(&l) {
                i += 1;
            }
            i += 1;
            continue;
        }
        let mut consumed_next = false;
        for (at, c) in w.char_indices().skip(1) {
            let after = at + c.len_utf8();
            if o.eval.contains(&c) {
                // `-e` ends the cluster: an attached rest or the next word is the program
                if w[after..].is_empty() {
                    if let Some(next) = rest.get(i + 1) {
                        out.push(*next);
                        consumed_next = true;
                    }
                    break;
                }
                if matches!(c, 'e' | 'E') {
                    out.push(&w[after..]);
                    break;
                }
                continue;
            }
            if o.attached.contains(&c) {
                if o.separate.contains(&c) && w[after..].is_empty() {
                    consumed_next = true;
                }
                break;
            }
        }
        i += 1 + usize::from(consumed_next);
    }
    out
}

/// The program operand of `awk`: the first operand that is not an option or an option's value
/// (`-f FILE` runs a file, which this scan does not read).
fn awk_program<'a>(rest: &[&'a str]) -> Option<&'a str> {
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        match w {
            "--" => return rest.get(i + 1).copied(),
            "-f" | "--file" => return None,
            "-v" | "-F" | "-e" | "--source" | "-W" => i += 2,
            _ if w.starts_with('-') && w.len() > 1 => i += 1,
            _ => return Some(w),
        }
    }
    None
}

/// The `-c PROGRAM` of a Python invocation, read only among the interpreter's own options.
fn python_c_program<'a>(rest: &[&'a str]) -> Option<&'a str> {
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if !w.starts_with('-') || w == "-" || w == "--" {
            return None;
        }
        if w == "-m" || w.starts_with("-m") {
            return None;
        }
        if matches!(w, "-W" | "-X") {
            i += 2;
            continue;
        }
        if !w.starts_with("--") && w[1..].contains('c') {
            return rest.get(i + 1).copied();
        }
        i += 1;
    }
    None
}

/// The literal-scan Deny for `cmd` (normalised command word) run with `rest`, if its program text
/// spells a system-directory path.
pub(in crate::detect) fn program_text_deny(cmd: &str, rest: &[&str]) -> Option<Decision> {
    programs_of(cmd, rest)
        .into_iter()
        .find_map(|(lang, program)| judge_program(lang, program))
}

/// The inline programs of `cmd` run with `rest`, each with the language it is read as.
pub(in crate::detect) fn programs_of<'a>(
    cmd: &str,
    rest: &[&'a str],
) -> Vec<(&'static str, &'a str)> {
    const PERL: Options = Options {
        eval: &['e', 'E'],
        attached: &['M', 'm', 'I', 'x', 'd', 'D', 'C', 'F', 'i', 'l', '0'],
        separate: &['I'],
        long_eval: &[],
        long_value: &[],
    };
    const RUBY: Options = Options {
        eval: &['e'],
        attached: &['r', 'I', 'C', 'x', 'K', 'E', 'i', 'F', 'W', 'T'],
        separate: &['r', 'I', 'C'],
        long_eval: &[],
        long_value: &[],
    };
    const NODE: Options = Options {
        eval: &['e', 'p'],
        attached: &['r', 'C'],
        separate: &['r', 'C'],
        long_eval: &["eval", "print"],
        long_value: &["require", "import", "loader", "conditions"],
    };
    match cmd {
        "perl" => eval_programs(rest, &PERL)
            .into_iter()
            .map(|p| ("perl", p))
            .collect(),
        "ruby" => eval_programs(rest, &RUBY)
            .into_iter()
            .map(|p| ("ruby", p))
            .collect(),
        "node" | "nodejs" => eval_programs(rest, &NODE)
            .into_iter()
            .map(|p| ("node", p))
            .collect(),
        "awk" | "gawk" | "mawk" | "nawk" => {
            awk_program(rest).map(|p| ("awk", p)).into_iter().collect()
        }
        c if c.starts_with("python") => python_c_program(rest)
            .map(|p| ("python", p))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::system_path_in as scan;

    #[test]
    fn finds_system_paths_at_token_boundaries_only() {
        assert_eq!(scan("unlink \"/etc/hosts\"").as_deref(), Some("/etc/hosts"));
        assert_eq!(
            scan("print > \"/etc/hosts\"").as_deref(),
            Some("/etc/hosts")
        );
        assert_eq!(scan("File.write(%q(/etc/x),1)").as_deref(), Some("/etc/x"));
        assert!(scan("a / b").is_none());
        assert!(scan("open('/tmp/x')").is_none());
        assert!(
            scan("x = y/etc/z").is_none(),
            "an interior `/etc` is not a path start"
        );
        assert!(scan("print > \"/dev/null\"").is_none());
    }
}
