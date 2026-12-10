//! The literal scan of an interpreter's program string (docs/specs/blastguard-policy.md section 3:
//! 「interpreter のプログラム文字列（`python3 -c`、`awk`、`ruby -e`、`node -e` 等）は文字列を字面の
//! まま検査し、§2 のパスが含まれていれば Deny。構文解析はしない」).
//!
//! `perl -e`, `ruby -e`, `node -e`, `awk` and the program of a Python `exec` / `eval` call are
//! read as text: any path-looking token of the program that lies inside a system directory
//! ([`crate::scope::is_inside_system_dir`]) is a Deny, whatever the program does with it. No
//! language is parsed, so a program that only READS such a path is refused too (the section's
//! own wording); a path the text does not spell (`"/e" + "tc"`) is outside this scan.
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

/// The Deny for a program text that spells a system-directory path.
fn judge_program(lang: &str, program: &str) -> Option<Decision> {
    let path = system_path_in(program)?;
    Some(super::shell_calls::system_path_call_in(format!(
        "the {lang} program text names the system path `{path}` (literal scan, policy section 3)"
    )))
}

/// The inline program of `perl`/`ruby` (`-e PROG`, `-E PROG`, `-pe PROG`, `-ne`, `-lane` ...) or
/// `node` (`-e`, `-p`, `--eval`, `--print`): the word after the cluster that ends in the eval flag.
fn eval_programs<'a>(rest: &[&'a str], flags: &[char], longs: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if w == "--" {
            break;
        }
        if let Some(l) = w.strip_prefix("--") {
            if let Some((name, value)) = l.split_once('=') {
                if longs.contains(&name) {
                    out.push(value);
                }
            } else if longs.contains(&l) {
                if let Some(next) = rest.get(i + 1) {
                    out.push(*next);
                    i += 1;
                }
            }
        } else if w.len() > 1 && w.starts_with('-') {
            let cluster: Vec<char> = w.chars().skip(1).collect();
            if let Some(p) = cluster.iter().position(|c| flags.contains(c)) {
                if p + 1 < cluster.len() {
                    // `-e'code'` : the rest of the cluster is the program
                    let attached: String = cluster[p + 1..].iter().collect();
                    if let Some(at) = w.find(attached.as_str()) {
                        out.push(&w[at..]);
                    }
                } else if let Some(next) = rest.get(i + 1) {
                    out.push(*next);
                    i += 1;
                }
            }
        }
        i += 1;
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

/// `-c` / `-m`-less Python programs: only a program that calls `exec` / `eval` / `compile` is
/// scanned as text (its other calls are judged by the Python audit).
fn python_exec_program<'a>(rest: &[&'a str]) -> Option<&'a str> {
    let at = rest.iter().position(|w| {
        w.starts_with('-') && !w.starts_with("--") && w.len() > 1 && w[1..].contains('c')
    })?;
    let program = rest.get(at + 1)?;
    ["exec(", "eval(", "compile(", "exec (", "eval ("]
        .iter()
        .any(|k| program.contains(k))
        .then_some(*program)
}

/// The literal-scan Deny for `cmd` (normalised command word) run with `rest`, if its program text
/// spells a system-directory path.
pub(in crate::detect) fn program_text_deny(cmd: &str, rest: &[&str]) -> Option<Decision> {
    let programs: Vec<(&str, &str)> = match cmd {
        "perl" => eval_programs(rest, &['e', 'E'], &[])
            .into_iter()
            .map(|p| ("perl", p))
            .collect(),
        "ruby" => eval_programs(rest, &['e'], &[])
            .into_iter()
            .map(|p| ("ruby", p))
            .collect(),
        "node" | "nodejs" => eval_programs(rest, &['e', 'p'], &["eval", "print"])
            .into_iter()
            .map(|p| ("node", p))
            .collect(),
        "awk" | "gawk" | "mawk" | "nawk" => {
            awk_program(rest).map(|p| ("awk", p)).into_iter().collect()
        }
        c if c.starts_with("python") => python_exec_program(rest)
            .map(|p| ("python", p))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    };
    programs
        .into_iter()
        .find_map(|(lang, program)| judge_program(lang, program))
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
