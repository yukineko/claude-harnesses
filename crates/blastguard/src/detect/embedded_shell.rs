//! The programs a line LITERALLY hands to a shell (docs/specs/blastguard-policy.md section 0).
//!
//! A heredoc or here-string body read by `bash` / `sh` / `zsh` / `dash` / `ksh` (also behind
//! `env`, `sudo -u x`, `exec`, `nohup`, ...), the literal of `sh -c`, an `eval` of literals,
//! `echo LIT | sh` and `bash <(echo LIT)` are command text that WILL run. The caller judges each
//! program with the same pipeline as a command typed with the same cwd; this module only finds the
//! text. A heredoc whose reader is not a shell (`cat > n.md <<EOF`) yields nothing: it is data.
//! Text it cannot read (a line over the parser's byte cap, an unparsed construct, a program that is
//! not a literal) yields nothing here; the existing complex-form rule judges those.

use super::ast::{analyze, literal_output, program_source, Analysis, ProgramSource, StdinSource};
use super::ast::{SimpleCommand, Value};

const SHELLS: [&str; 5] = ["bash", "sh", "zsh", "dash", "ksh"];
const WRAPPERS: [&str; 9] = [
    "env", "sudo", "doas", "exec", "nohup", "command", "time", "timeout", "nice",
];

fn base(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

/// Index of the shell word in `argv` when the command is a shell, possibly behind wrappers.
fn shell_index(cmd: &SimpleCommand) -> Option<usize> {
    let Value::Literal(first) = &cmd.argv.first()?.value else {
        return None;
    };
    if SHELLS.contains(&base(first)) {
        return Some(0);
    }
    if !WRAPPERS.contains(&base(first)) {
        return None;
    }
    cmd.argv
        .iter()
        .position(|w| matches!(&w.value, Value::Literal(s) if SHELLS.contains(&base(s))))
}

/// What a line hands to a shell.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Extraction {
    /// The literal programs, in order, without duplicates.
    pub programs: Vec<String>,
    /// A command word of the line, or an `eval` operand, is not a literal: what runs is not known
    /// (the caller refuses, as the complex-form rule already does for such a command).
    pub undetermined: bool,
}

/// The programs the line hands to a shell.
pub fn shell_programs(command: &str) -> Extraction {
    let Analysis::Known(script) = analyze(command) else {
        return Extraction::default();
    };
    let mut undetermined = false;
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !s.trim().is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    for c in &script.commands {
        match c.argv.first().map(|w| &w.value) {
            None => continue,
            Some(Value::Undetermined(_)) => {
                undetermined = true;
                continue;
            }
            Some(Value::Literal(w)) if base(w) == "eval" => {
                let mut words: Vec<&str> = Vec::new();
                for a in &c.argv[1..] {
                    match &a.value {
                        Value::Literal(s) => words.push(s),
                        Value::Undetermined(_) => undetermined = true,
                    }
                }
                if !undetermined {
                    push(words.join(" "));
                }
                continue;
            }
            Some(Value::Literal(_)) => {}
        }
        let Some(i) = shell_index(c) else { continue };
        let mut t = c.clone();
        t.argv = c.argv[i..].to_vec();
        match program_source(&t) {
            Some(ProgramSource::InlineLiteral(b))
            | Some(ProgramSource::Stdin(StdinSource::Literal(b))) => push(b),
            _ => {}
        }
        // `bash <(echo LIT)`: the first operand is a process substitution of a literal writer.
        let operand = t.argv[1..]
            .iter()
            .find(|w| !w.raw.starts_with('-'))
            .map(|w| w.raw.as_str());
        if let Some(inner) = operand
            .and_then(|r| r.strip_prefix("<("))
            .and_then(|r| r.strip_suffix(')'))
        {
            if let Analysis::Known(s) = analyze(inner) {
                if let [only] = s.commands.as_slice() {
                    if let Some(text) = literal_output(only) {
                        push(text);
                    }
                }
            }
        }
    }
    Extraction {
        programs: out,
        undetermined,
    }
}

#[cfg(test)]
mod tests {
    use super::shell_programs as extract;

    fn shell_programs(c: &str) -> Vec<String> {
        extract(c).programs
    }

    #[test]
    fn an_unknown_command_word_is_undetermined() {
        assert!(extract("$CMD <<< 'ls'").undetermined);
        assert!(extract("eval \"$X\"").undetermined);
        assert!(!extract("ls").undetermined);
    }

    #[test]
    fn finds_the_programs_a_shell_is_fed() {
        assert_eq!(
            shell_programs("bash <<'EOF'\nrm -rf x\nEOF"),
            ["rm -rf x\n"]
        );
        assert_eq!(shell_programs("env bash <<< 'ls'"), ["ls\n"]);
        assert_eq!(shell_programs("sh -c 'ls'"), ["ls"]);
        assert_eq!(shell_programs("bash <(echo 'ls -l')"), ["ls -l\n"]);
        assert_eq!(shell_programs("echo 'ls' | zsh"), ["ls\n"]);
        assert_eq!(shell_programs("eval 'ls' 'x'"), ["ls x"]);
    }

    #[test]
    fn data_heredocs_and_plain_runs_yield_nothing() {
        assert!(shell_programs("cat > n.md <<'EOF'\nrm -rf x\nEOF").is_empty());
        assert!(shell_programs("echo bash <<'EOF'\nrm -rf x\nEOF").is_empty());
        assert!(shell_programs("bash script.sh").is_empty());
        assert!(shell_programs("ls").is_empty());
    }
}
