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

/// The system-directory path spelled in `program`, if any.
fn system_path_in(program: &str) -> Option<String> {
    let chars: Vec<char> = program.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let starts_token = chars[i] == '/' && (i == 0 || !is_path_char(chars[i - 1]));
        if !starts_token {
            i += 1;
            continue;
        }
        let end = (i..chars.len())
            .find(|&j| !is_path_char(chars[j]))
            .unwrap_or(chars.len());
        let token: String = chars[i..end].iter().collect();
        if token.len() > 1 && crate::scope::is_inside_system_dir(&token) {
            return Some(token);
        }
        i = end.max(i + 1);
    }
    None
}

/// The protected root (the home directory, a main checkout) or a parent of one that `program`
/// spells as an absolute path, if any (`rules/main_delete.toml`, policy section 0).
fn protected_root_in(program: &str, hit: &dyn Fn(&str) -> bool) -> Option<String> {
    let chars: Vec<char> = program.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '/' || (i > 0 && is_path_char(chars[i - 1])) {
            i += 1;
            continue;
        }
        let end = (i..chars.len())
            .find(|&j| !is_path_char(chars[j]))
            .unwrap_or(chars.len());
        let token: String = chars[i..end].iter().collect();
        // `/` and `//` (a comment, a division) say nothing; a path has a name in it.
        if token.chars().any(|c| !matches!(c, '/' | '.')) && hit(&token) {
            return Some(token);
        }
        i = end.max(i + 1);
    }
    None
}

/// The Deny for a program text that spells a system-directory path (or a protected root of the
/// main checkout) and a verb.
fn judge_program(lang: &str, program: &str) -> Option<Decision> {
    if !crate::detect::program_has_verb(program) {
        return None;
    }
    let (path, what) = match system_path_in(program) {
        Some(p) => (p, "system path"),
        None => (
            protected_root_in(program, &crate::main_delete::text_names_protected_root)?,
            "protected path (main checkout)",
        ),
    };
    Some(deny_naming(lang, what, &path))
}

fn deny_naming(lang: &str, what: &str, path: &str) -> Decision {
    super::shell_calls::system_path_call_in(format!(
        "the {lang} program text names the {what} `{path}` (literal scan, policy section 3)"
    ))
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

/// The protected path (the home directory, a main checkout or a parent of one, as `hit` says)
/// that the inline program of `cmd` spells together with a verb, if any (policy section 0).
pub(in crate::detect) fn protected_root_program(
    cmd: &str,
    rest: &[&str],
    hit: &dyn Fn(&str) -> bool,
) -> Option<String> {
    programs_of(cmd, rest)
        .into_iter()
        .filter(|(_, program)| crate::detect::program_has_verb(program))
        .find_map(|(_, program)| protected_root_in(program, hit))
}

/// The inline programs of `cmd` run with `rest`, each with the language it is read as.
fn programs_of<'a>(cmd: &str, rest: &[&'a str]) -> Vec<(&'static str, &'a str)> {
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
